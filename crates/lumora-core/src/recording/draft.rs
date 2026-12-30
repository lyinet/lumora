//! A recording is a directory of independently playable MP4s until publication.
//! Only the last, unsealed file can have a torn tail. No paths from disk are
//! deserialised. A crash during assembly leaves the original segments in place.

use crate::click_log::{sidecar_path, EventLog, SCHEMA_VERSION};
use crate::filename::unique_path;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const EXT: &str = "lumorarec";
const MAGIC: &[u8] = b"Lumora recording 1\n";

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "incomplete recording")
}

/// Locate the last complete media payload without loading encoded frames.
/// Classic MP4s need both moov and mdat. Fragmented files need the init
/// segment and at least one complete moof/mdat pair. A zero-sized box
/// extends to EOF, so its completeness cannot be established after a crash.
/// This is a structural bound; the media reader must still validate the clip.
pub fn complete_prefix(input: &mut (impl Read + Seek)) -> io::Result<u64> {
    let len = input.seek(SeekFrom::End(0))?;
    let mut next = len;
    scan_prefix(len, |pos, _| {
        if pos != next {
            input.seek(SeekFrom::Start(pos))?;
        }
        let mut word = [0; 8];
        input.read_exact(&mut word)?;
        next = pos + 8;
        Ok(word)
    })
}

// Cover short init boxes plus a compact moof and the following mdat header.
const INITIAL: usize = 192;
const WINDOW: usize = 2048;
const PACKED_WINDOW: usize = 2 * WINDOW;
// Cover up to 64 bytes of intervening boxes plus an extended mdat header.
const SHORT_REFILL: usize = 64 + 16;

// Count consecutive compact header groups between wider ones. One run
// suggests a shorter read in the middle of the next run. Two equal runs
// let us trim its full length without lowering the normal span.
#[derive(Default)]
struct CompactRuns {
    current: u8,
    previous: u8,
    predicted: u8,
    probe_missed: bool,
    missed: bool,
}

impl CompactRuns {
    #[inline]
    fn limit(&mut self, needed: u64, refilled: bool, ahead: usize) -> usize {
        if self.missed {
            return ahead;
        }
        if needed <= INITIAL as u64 {
            self.current = self.current.saturating_add(1);
            // Arm a trial only after the first compact group arrives.
            // Leave the last slot at full span for a one-group shift.
            if self.current == 1 && self.predicted == 0 && (3..u8::MAX).contains(&self.previous) && !self.probe_missed {
                self.predicted = self.previous - 1;
            }
        } else {
            if self.current < self.predicted {
                if self.predicted == self.previous {
                    // An established prediction missed. Stop speculating.
                    self.missed = true;
                    return ahead;
                }
                // Only the shorter trial missed. Matching runs can
                // still establish a reliable interval later in the file.
                self.probe_missed = true;
            }
            // Saturated counts can represent unequal runs.
            // After a refill, let the next read use the newly grown span.
            let repeated = self.current == self.previous && self.current < u8::MAX;
            self.predicted = if repeated && !refilled { self.current } else { 0 };
            self.previous = std::mem::take(&mut self.current);
        }
        if self.current < self.predicted {
            ahead.min(INITIAL)
        } else {
            ahead
        }
    }
}

#[derive(Default)]
struct HeaderSpan {
    bytes: usize,
    last_shrunk: usize,
    small_groups: usize,
    peak: usize,
    compact: CompactRuns,
    grew: bool,
    ramp: bool,
}

impl HeaderSpan {
    #[inline]
    fn predict(&mut self, needed: u64, refilled: bool) -> usize {
        let ahead = self.update_span(needed, refilled);
        self.compact.limit(needed, refilled, ahead)
    }

    // A group contains all header words between two large jumps. Retain
    // the high-water mark through brief dips and alternating header sizes.
    #[inline]
    fn update_span(&mut self, needed: u64, refilled: bool) -> usize {
        const STEP: usize = 32;
        const SHRINK_AFTER: usize = 8;
        if needed > self.bytes as u64 {
            let rounded = (needed.min(WINDOW as u64) as usize).next_multiple_of(STEP);
            if self.bytes == 0 {
                // Allow drift on the first prediction only. Groups up to
                // 32 bytes get 64 bytes, larger groups at least 128.
                self.bytes = rounded;
                return if rounded == STEP { 64 } else { rounded.max(128).next_multiple_of(64) };
            }
            return self.grow(rounded, refilled);
        }
        self.grew = false;
        if needed <= (self.bytes / 2) as u64 && self.bytes > self.last_shrunk.max(STEP) {
            // Shrink each high-water mark at most once. If the same wide
            // group keeps returning, repeated misses cost more than the slack.
            self.peak = self.peak.max(needed as usize);
            self.small_groups += 1;
            if self.small_groups < SHRINK_AFTER {
                // After successive increases, two compact groups suggest
                // the burst is over. Trim only the read, keeping the peak
                // and learned span in case a wider group returns.
                if self.ramp && self.small_groups >= 2 && self.peak <= INITIAL {
                    return self.bytes.min(INITIAL);
                }
                return self.bytes;
            }
            self.last_shrunk = self.bytes;
            self.bytes = self.peak.next_multiple_of(STEP);
        }
        self.ramp = false;
        if self.small_groups != 0 {
            self.small_groups = 0;
            self.peak = 0;
        }
        self.bytes
    }

    // Keep the extra prediction work off the path for stable headers.
    #[inline(never)]
    fn grow(&mut self, rounded: usize, refilled: bool) -> usize {
        self.ramp = self.grew;
        self.grew = true;
        self.small_groups = 0;
        self.peak = 0;
        // A hit in a wider read can still outgrow the learned span.
        // Keep doubling while it fits so a plateau doesn't cost a refill.
        let double = refilled || (self.ramp && self.bytes <= WINDOW / 2);
        let floor = if double { 2 * self.bytes } else { self.bytes };
        // A refill just beyond compact headers can start a ramp. Cover
        // one more doubling, risking at most 2 * INITIAL extra bytes.
        let compact_growth = refilled && self.bytes <= INITIAL && rounded > INITIAL && rounded <= 2 * INITIAL;
        self.bytes = rounded.max(floor).min(WINDOW);
        // Widen only the next read. A plateau or drop uses the learned span.
        if self.ramp || compact_growth {
            (2 * self.bytes).min(WINDOW)
        } else {
            self.bytes
        }
    }
}

// Only a jump past an mdat is evidence of a large payload. A wide
// moof can be followed by tightly packed data.
enum ReadHint {
    Normal,
    AfterMoov,
    AfterMdat,
    MediaHeader,
    AfterPadding,
}

// Try at most one short refill per group. If the compact window after
// padding misses, retire only that prediction. An ordinary short refill
// that misses still disables both predictions for the rest of the file.
#[derive(Default)]
enum RefillState {
    #[default]
    Full,
    Eligible,
    Trimmed,
    Padded,
}

#[derive(Default)]
struct Refill {
    state: RefillState,
    padding_missed: bool,
    disabled: bool,
}

impl Refill {
    #[inline]
    fn jump(&mut self, hint: ReadHint) {
        self.state = if matches!(hint, ReadHint::AfterMdat) { RefillState::Eligible } else { RefillState::Full };
    }

    #[inline]
    fn size(&mut self, hint: ReadHint) -> usize {
        use RefillState::*;
        if self.disabled {
            return WINDOW;
        }
        let (next, size) = match (&self.state, hint) {
            (Eligible, ReadHint::MediaHeader) => (Trimmed, SHORT_REFILL),
            // Padding already in the prediction can precede more boxes.
            (Eligible, ReadHint::AfterPadding) if !self.padding_missed => (Padded, INITIAL),
            (Padded, _) => {
                self.padding_missed = true;
                (Full, WINDOW)
            }
            (Trimmed, _) => {
                self.disabled = true;
                (Full, WINDOW)
            }
            _ => (Full, WINDOW),
        };
        self.state = next;
        size
    }
}

/// Positional version of [`complete_prefix`]. Supply the file's observed
/// length and a reader that fills the entire slice at the given offset.
/// Adjacent headers often fit in one read, even across a moof/mdat pair.
/// Skip large payloads and cap read-ahead independently of box sizes.
pub fn complete_prefix_at(
    len: u64,
    mut read_exact_at: impl FnMut(&mut [u8], u64) -> io::Result<()>,
) -> io::Result<u64> {
    let mut window = [0; PACKED_WINDOW];
    let max_gap = (WINDOW - 8) as u64;
    let (mut base, mut limit) = (0, 0);
    let (mut previous, mut anchor) = (0, 0);
    let mut span = HeaderSpan::default();
    let mut refill = Refill::default();
    scan_prefix(len, |pos, hint| {
        let last = std::mem::replace(&mut previous, pos);
        // Compare consecutive words so adjacent boxes can still share
        // a full refill after crossing a window boundary.
        let cached = pos + 8 <= limit;
        let ahead = if cached || pos - last <= max_gap {
            // Before the first jump, keep only the last spacing (usually
            // moof to mdat) so the init segment cannot inflate later reads.
            if span.bytes == 0 {
                anchor = last;
            }
            if cached {
                let start = (pos - base) as usize;
                return Ok(window[start..start + 8].try_into().unwrap());
            }
            if pos == 0 {
                INITIAL
            } else {
                // A nearby mdat exhausted a full window. Coalesce the
                // next two windows only while fragments stay packed.
                let packed = matches!(hint, ReadHint::AfterMdat) && limit - base >= WINDOW as u64;
                let size = refill.size(hint);
                if packed {
                    PACKED_WINDOW
                } else {
                    size
                }
            }
        } else if matches!(hint, ReadHint::AfterMoov) {
            // A large init box tells us nothing about fragment spacing.
            // Give the first moof/mdat the same room as after a short init
            // refill, and measure from here even if the moof itself is huge.
            anchor = pos;
            span = HeaderSpan::default();
            WINDOW
        } else {
            refill.jump(hint);
            // Include every word since the last jump, even extended sizes.
            let start = std::mem::replace(&mut anchor, pos);
            span.predict(last - start + 8, base > start)
        };
        let count = (len - pos).min(ahead as u64) as usize;
        read_exact_at(&mut window[..count], pos)?;
        base = pos;
        limit = pos + count as u64;
        Ok(window[..8].try_into().unwrap())
    })
}

fn scan_prefix(len: u64, mut word_at: impl FnMut(u64, ReadHint) -> io::Result<[u8; 8]>) -> io::Result<u64> {
    let (mut pos, mut end) = (0, 0);
    let (mut moov, mut data, mut fragment, mut fragmented) = (false, false, false, false);
    let mut hint = ReadHint::Normal;
    while len - pos >= 8 {
        let head = word_at(pos, hint)?;
        hint = ReadHint::Normal;
        let mut size = u32::from_be_bytes(head[..4].try_into().unwrap()) as u64;
        if size == 1 {
            if len - pos < 16 {
                break;
            }
            let size_hint = if &head[4..] == b"mdat" { ReadHint::MediaHeader } else { ReadHint::Normal };
            size = u64::from_be_bytes(word_at(pos + 8, size_hint)?);
            if size < 16 {
                break;
            }
        }
        if size < 8 || size > len - pos {
            break;
        }
        pos += size;
        match &head[4..] {
            b"ftyp" if pos == size => continue,
            _ if pos == size => break,
            b"moov" if !moov => {
                moov = true;
                hint = ReadHint::AfterMoov;
            }
            b"moof" if moov && !fragment => {
                fragment = true;
                hint = ReadHint::MediaHeader;
                fragmented = true;
            }
            b"mdat" if fragment => {
                fragment = false;
                data = true;
                hint = ReadHint::AfterMdat;
            }
            b"mdat" if !fragmented => data = true,
            b"moov" | b"moof" | b"mdat" | b"ftyp" => break,
            // Padding can begin in the predicted window but push the
            // mdat out of it. Refill still permits only one short read.
            _ if fragment => hint = ReadHint::AfterPadding,
            _ => {}
        }
        if moov && data && !fragment {
            end = pos;
        }
    }
    if end == 0 {
        Err(invalid())
    } else {
        Ok(end)
    }
}

fn regular(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(true),
        Ok(_) => Err(invalid()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Publish without overwriting a file that appeared after the name check.
/// Hard-linking also keeps the ordinary, one-segment stop independent of
/// recording length. Copy exclusively on volumes without hard links.
pub fn publish(source: &Path, destination: &Path) -> io::Result<()> {
    if !regular(source)? {
        return Err(invalid());
    }
    match fs::hard_link(source, destination) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        Err(_) => {
            let mut input = File::open(source)?;
            let mut output = File::create_new(destination)?;
            let result = io::copy(&mut input, &mut output).and_then(|_| output.sync_all());
            if result.is_err() {
                let _ = fs::remove_file(destination);
            }
            result
        }
    }
}

#[derive(Debug)]
pub struct Draft {
    dir: PathBuf,
    profile: u8,
    segments: usize,
}

impl Draft {
    /// Profile bits identify codec, system sound and microphone, never the
    /// device name, target window, click contents or any credentials.
    pub fn create(parent: &Path, stem: &str, profile: u8) -> io::Result<Self> {
        if Path::new(stem).file_name() != Some(stem.as_ref()) || profile > 7 {
            return Err(invalid());
        }
        let dir = unique_path(parent, stem, EXT, |p| p.symlink_metadata().is_ok());
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir)?;
        let draft = Self { dir, profile, segments: 0 };
        let result = (|| -> io::Result<()> {
            let mut file = File::create_new(draft.dir.join("profile"))?;
            file.write_all(MAGIC)?;
            file.write_all(&[profile])?;
            file.sync_all()
        })();
        if let Err(e) = result {
            draft.clean();
            return Err(e);
        }
        Ok(draft)
    }

    pub fn open(dir: PathBuf) -> io::Result<Self> {
        if !dir.extension().is_some_and(|e| e == EXT) || !dir.symlink_metadata()?.is_dir() {
            return Err(invalid());
        }
        let path = dir.join("profile");
        if !regular(&path)? || path.metadata()?.len() != MAGIC.len() as u64 + 1 {
            return Err(invalid());
        }
        let mut header = [0; MAGIC.len() + 1];
        File::open(path)?.read_exact(&mut header)?;
        if !header.starts_with(MAGIC) || header[MAGIC.len()] > 7 {
            return Err(invalid());
        }
        let mut draft = Self { dir, profile: header[MAGIC.len()], segments: 0 };
        for entry in fs::read_dir(&draft.dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with("segment-") && name.ends_with(".mp4") {
                draft.segments += 1;
            }
        }
        // A missing middle segment must never silently shorten the movie.
        for path in draft.paths() {
            if !regular(&path)? {
                return Err(invalid());
            }
        }
        Ok(draft)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn profile(&self) -> u8 {
        self.profile
    }

    pub fn pending(&self) -> PathBuf {
        self.dir.join("pending.mp4")
    }

    fn segment(&self, index: usize) -> PathBuf {
        self.dir.join(format!("segment-{index:08}.mp4"))
    }

    pub fn paths(&self) -> impl ExactSizeIterator<Item = PathBuf> + '_ {
        (0..self.segments).map(|i| self.segment(i))
    }

    pub fn destination(&self) -> PathBuf {
        let stem = self.dir.file_stem().unwrap_or_default().to_string_lossy();
        unique_path(self.dir.parent().unwrap_or(Path::new(".")), &stem, "mp4", |p| {
            p.symlink_metadata().is_ok() || sidecar_path(p).symlink_metadata().is_ok()
        })
    }

    /// Seal only after the writer has completed successfully.
    pub fn seal(&mut self) -> io::Result<PathBuf> {
        let dest = self.segment(self.segments);
        if !regular(&self.pending())? || regular(&dest)? {
            return Err(invalid());
        }
        fs::rename(self.pending(), &dest)?;
        self.segments += 1;
        Ok(dest)
    }

    /// Validate a crashed writer's prefix in isolation. Never truncate the
    /// original, including when a decoder rejects the recovered bytes.
    pub fn recover(&mut self, playable: impl FnOnce(&Path) -> bool) -> io::Result<bool> {
        let pending = self.pending();
        if !regular(&pending)? {
            return Ok(false);
        }
        let file = File::open(&pending)?;
        let len = file.metadata()?.len();
        #[cfg(unix)]
        let end = {
            use std::os::unix::fs::FileExt;
            complete_prefix_at(len, |buf, at| file.read_exact_at(buf, at))?
        };
        #[cfg(not(unix))]
        let end = complete_prefix(&mut &file)?;
        let unchanged = || -> io::Result<()> {
            if pending.metadata()?.len() != len {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "recording is still changing"));
            }
            Ok(())
        };
        if end == len {
            let valid = playable(&pending);
            unchanged()?;
            if !valid {
                return Err(invalid());
            }
            self.seal()?;
        } else {
            let tmp = unique_path(&self.dir, "prefix", "mp4", |p| p.symlink_metadata().is_ok());
            // Positional reads leave the newly opened file at byte zero.
            #[cfg(not(unix))]
            (&file).rewind()?;
            let mut output = File::create_new(&tmp)?;
            let result = (|| {
                if io::copy(&mut file.take(end), &mut output)? != end {
                    return Err(invalid());
                }
                output.sync_all()?;
                drop(output);
                let valid = playable(&tmp);
                unchanged()?;
                if !valid {
                    return Err(invalid());
                }
                // Replace the pending file atomically, then seal. A crash in
                // between cannot cause the same segment to play twice.
                fs::rename(&tmp, &pending)?;
                self.seal().map(|_| ())
            })();
            if result.is_err() {
                let _ = fs::remove_file(tmp);
            }
            result?;
        }
        Ok(true)
    }

    /// Leave a rejected, unsealed take available for manual inspection.
    /// Only valid when an earlier checkpoint can still be saved.
    pub fn keep_rejected_tail(&self) -> io::Result<()> {
        if self.segments == 0 || !regular(&self.pending())? {
            return Err(invalid());
        }
        let dest = unique_path(&self.dir, "incomplete", "mp4", |p| p.symlink_metadata().is_ok());
        if regular(&dest)? {
            return Err(invalid());
        }
        fs::rename(self.pending(), dest)
    }

    /// Merge already-mapped clicks using the exact insertion boundaries of
    /// the composition. A crashed take may not have a click log at all.
    pub fn event_log(&self, dest: &Path, boundaries: &[f64]) -> Option<EventLog> {
        if boundaries.len() != self.segments + 1
            || boundaries.first() != Some(&0.0)
            || boundaries.windows(2).any(|p| !p[1].is_finite() || p[1] < p[0])
        {
            return None;
        }
        let mut merged: Option<EventLog> = None;
        for (path, range) in self.paths().zip(boundaries.windows(2)) {
            let side = sidecar_path(&path);
            if !regular(&side).unwrap_or(false) {
                continue;
            }
            let Ok(json) = fs::read_to_string(side) else { continue };
            let Ok(mut log) = EventLog::from_json(&json) else { continue };
            if log.schema_version != SCHEMA_VERSION {
                continue;
            }
            log.clicks.retain_mut(|click| {
                if !(0.0..=range[1] - range[0]).contains(&click.t) {
                    return false;
                }
                click.t += range[0];
                true
            });
            if let Some(first) = &mut merged {
                first.clicks.extend(log.clicks);
            } else {
                merged = Some(log);
            }
        }
        let mut log = merged?;
        log.recording.movie = dest.file_name()?.to_string_lossy().into_owned();
        log.recording.duration = *boundaries.last()?;
        Some(log)
    }

    /// Cleanup is deliberately non-recursive. Never delete unrelated files
    /// or an unsealed pending movie, even when the last segment failed.
    pub fn clean(self) {
        for path in self.paths() {
            let _ = fs::remove_file(sidecar_path(&path));
            let _ = fs::remove_file(path);
        }
        if !self.pending().exists() {
            let _ = fs::remove_file(self.dir.join("profile"));
            let _ = fs::remove_dir(self.dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::click_log::{AppContext, Modifiers, MouseButton, RawClick, RecordingGeometry};
    use crate::geometry::{Point, Rect};
    use std::io::Cursor;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("lumora-draft-{}-{id}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        fn draft(&self) -> Draft {
            Draft::create(&self.0, "Movie 录屏", 3).unwrap()
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn boxes(kinds: &[&[u8; 4]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for kind in kinds {
            bytes.extend(12u32.to_be_bytes());
            bytes.extend_from_slice(*kind);
            bytes.extend([0; 4]);
        }
        bytes
    }

    fn positional(bytes: &[u8]) -> io::Result<u64> {
        complete_prefix_at(bytes.len() as u64, |buf, at| {
            let start = at as usize;
            buf.copy_from_slice(&bytes[start..start + buf.len()]);
            Ok(())
        })
    }

    fn append_fragment(bytes: &mut Vec<u8>, moof: u32) -> usize {
        append_sized_fragment(bytes, moof, 4096)
    }

    fn append_sized_fragment(bytes: &mut Vec<u8>, moof: u32, mdat: u32) -> usize {
        let start = bytes.len();
        bytes.extend(moof.to_be_bytes());
        bytes.extend(b"moof");
        bytes.resize(start + moof as usize, 0);
        bytes.extend(mdat.to_be_bytes());
        bytes.extend(b"mdat");
        bytes.resize(bytes.len() + mdat as usize - 8, 0);
        start
    }

    fn complete_reads(bytes: &[u8]) -> Vec<(usize, usize)> {
        let mut reads = vec![];
        let end = complete_prefix_at(bytes.len() as u64, |buf, at| {
            let start = at as usize;
            reads.push((start, buf.len()));
            buf.copy_from_slice(&bytes[start..start + buf.len()]);
            Ok(())
        })
        .unwrap();
        assert_eq!(end, bytes.len() as u64);
        reads
    }

    #[test]
    fn payload_jumps_reuse_just_enough_of_the_first_header_spacing() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        append_fragment(&mut bytes, 96);
        // The first mdat starts at 120. The next one fits exactly in 128 B.
        let second = append_fragment(&mut bytes, 120);
        let third = append_fragment(&mut bytes, 120);
        assert_eq!(complete_reads(&bytes), [(0, INITIAL), (second, 128), (third, 128)]);
    }

    #[test]
    fn init_metadata_does_not_set_the_span_of_every_fragment() {
        for size in [1024u32, 2040, 2041, 4096] {
            let mut bytes = boxes(&[b"ftyp", b"moov"]);
            bytes[12..16].copy_from_slice(&size.to_be_bytes());
            bytes.resize(12 + size as usize, 0);
            let first = append_fragment(&mut bytes, 128);
            let second = append_fragment(&mut bytes, 128);
            let third = append_fragment(&mut bytes, 128);
            assert_eq!(complete_reads(&bytes), [(0, INITIAL), (first, WINDOW), (second, 192), (third, 160)]);
        }
    }

    #[test]
    fn isolated_wide_headers_expire_but_periodic_ones_keep_their_window() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        append_fragment(&mut bytes, 1536);
        let mut expected = vec![(0, INITIAL), (1560, WINDOW)];
        for i in 0..=16 {
            // A second wide header after seven small ones restarts the count.
            let moof = if i == 7 { 1536 } else { [128, 512][i % 2] };
            let at = append_fragment(&mut bytes, moof);
            let count = match i {
                0 => 1600,
                // Every other read is capped after two compact runs.
                // The underlying span still shrinks to 544 at i = 16.
                4..=16 if i % 2 == 0 => INITIAL,
                _ => 1568,
            };
            expected.push((at, count));
        }
        assert_eq!(complete_reads(&bytes), expected);
        // A later wide header still triggers a refill and grows the next read.
        let wide = append_fragment(&mut bytes, 1024);
        let next = append_fragment(&mut bytes, 1080);
        expected.extend([(wide, 544), (wide + 1024, SHORT_REFILL), (next, 1088)]);
        assert_eq!(complete_reads(&bytes), expected);
    }

    #[test]
    fn a_recurring_wide_group_only_pays_for_one_failed_shrink() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        let mut starts = vec![];
        for i in 0..=27 {
            starts.push(append_fragment(&mut bytes, if i % 9 == 0 { 1536 } else { 128 }));
        }
        let reads = complete_reads(&bytes);
        assert_eq!(reads.len(), starts.len() + 2);
        assert_eq!(reads[10..12], [(starts[9], 160), (starts[9] + 1536, SHORT_REFILL)]);
        assert_eq!(reads[20], (starts[18], 1568));
        assert_eq!(reads[29], (starts[27], 1568));
    }

    #[test]
    fn compact_runs_trim_only_the_predicted_groups() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        let mut starts = vec![];
        for moof in [512, 128, 184, 512, 128, 184, 512, 128, 184, 512] {
            starts.push(append_fragment(&mut bytes, moof));
        }
        let reads = complete_reads(&bytes);
        assert_eq!(reads.len(), starts.len() + 1);
        // The 184-byte moof plus mdat header fits the compact window exactly.
        assert_eq!(reads[5..7], [(starts[4], 544), (starts[5], 544)]);
        assert_eq!(reads[8..], [(starts[7], INITIAL), (starts[8], INITIAL), (starts[9], 544)]);
    }

    #[test]
    fn first_repeat_trims_only_the_interior_of_a_compact_run() {
        for count in [0, 1, 2, 3, 4, 7, 8] {
            let mut bytes = boxes(&[b"ftyp", b"moov"]);
            append_fragment(&mut bytes, 1536);
            for _ in 0..count {
                append_fragment(&mut bytes, 128);
            }
            // At eight groups the normal shrink causes a refill. Keep
            // the newly grown span on the first read in that case too.
            append_fragment(&mut bytes, 1536);
            let mut expected = vec![];
            for i in 0..count.max(1) {
                let size = if i > 0 && i + 1 < count { INITIAL } else { 1568 };
                expected.push((append_fragment(&mut bytes, 184), size));
            }
            assert!(complete_reads(&bytes).ends_with(&expected));
        }
    }

    #[test]
    fn a_missed_probe_keeps_confirmed_runs_available() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        let mut starts = vec![];
        // The second run ends during the probe. Do not retry after the
        // third run, but two runs of four still predict the fifth run.
        for count in [4, 1, 4, 4, 4] {
            starts.push(append_fragment(&mut bytes, 1536));
            for _ in 0..count {
                starts.push(append_fragment(&mut bytes, 128));
            }
        }
        let reads = complete_reads(&bytes);
        assert_eq!(reads.len(), starts.len() + 2);
        assert_eq!(reads[8..10], [(starts[7], INITIAL), (starts[7] + 1536, SHORT_REFILL)]);
        for i in 8..starts.len() {
            let count = if i >= 18 { INITIAL } else { 1568 };
            assert_eq!(reads[i + 2], (starts[i], count));
        }
    }

    #[test]
    fn run_probe_includes_the_last_media_word_and_propagates_errors() {
        check_compact_boundary(&[1536, 128, 128, 128, 1536, 128], 1568);
    }

    #[test]
    fn early_wide_group_refills_once_and_disables_run_prediction() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        let mut starts = vec![];
        for moof in [512, 128, 128, 512, 128, 128, 512, 128, 185, 128, 128, 512, 128, 128, 512, 128] {
            starts.push(append_fragment(&mut bytes, moof));
        }
        let reads = complete_reads(&bytes);
        let header = starts[8] + 185;
        assert_eq!(reads.len(), starts.len() + 2);
        assert_eq!(reads[9..11], [(starts[8], INITIAL), (header, SHORT_REFILL)]);
        assert_eq!(reads.last(), Some(&(starts[15], 544)));
        for cut in header..=header + 8 {
            assert_eq!(positional(&bytes[..cut]).unwrap(), starts[8] as u64);
        }
        let result = complete_prefix_at(bytes.len() as u64, |buf, at| {
            if at == header as u64 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let start = at as usize;
            buf.copy_from_slice(&bytes[start..start + buf.len()]);
            Ok(())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn longer_compact_runs_restore_the_normal_span_then_relearn() {
        let mut runs = CompactRuns::default();
        for expected in [544, INITIAL] {
            assert_eq!(runs.limit(136, false, 544), 544);
            assert_eq!(runs.limit(520, false, 544), expected);
        }
        // A late wide group sees the normal span. Two longer runs
        // confirm the new spacing without limiting the wide group.
        for expected in [544, INITIAL] {
            assert_eq!(runs.limit(136, false, 544), 544);
            assert_eq!(runs.limit(136, false, 544), 544);
            assert_eq!(runs.limit(520, false, 544), expected);
        }
        assert_eq!(runs.limit(136, false, 544), INITIAL);
        assert_eq!(runs.limit(136, false, 544), 544);
    }

    #[test]
    fn saturated_compact_runs_never_trigger_a_prediction() {
        let mut runs = CompactRuns::default();
        for length in [255, 256, 512] {
            for _ in 0..length {
                assert_eq!(runs.limit(20, false, 544), 544);
            }
            assert_eq!(runs.limit(520, false, 544), 544);
        }
    }

    #[test]
    fn extended_init_prefetch_is_bounded_and_propagates_errors() {
        let mut bytes = boxes(&[b"ftyp"]);
        bytes.extend(1u32.to_be_bytes());
        bytes.extend(b"moov");
        bytes.extend(4096u64.to_be_bytes());
        bytes.resize(12 + 4096, 0);
        let first = append_fragment(&mut bytes, 512);
        let second = append_fragment(&mut bytes, 512);
        assert_eq!(complete_reads(&bytes), [(0, INITIAL), (first, WINDOW), (second, 576)]);
        for cut in [first - 1, first, first + 7, first + 8, first + 519, second - 1, second] {
            assert_eq!(positional(&bytes[..cut]).ok(), (cut == second).then_some(second as u64));
        }
        let result = complete_prefix_at(bytes.len() as u64, |buf, at| {
            if at == first as u64 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            assert_eq!(at, 0);
            buf.copy_from_slice(&bytes[..buf.len()]);
            Ok(())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn adjacent_headers_use_the_previous_word_even_across_a_full_window() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        for _ in 0..8 {
            append_sized_fragment(&mut bytes, 128, 520);
        }
        // At 2744 the previous word is only 128 bytes away, despite
        // being more than a full window past the refill at 672.
        assert_eq!(complete_reads(&bytes), [(0, INITIAL), (672, 2048), (2744, 2048)]);
    }

    #[test]
    fn first_jump_padding_handles_drift_without_widening_later_reads() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        append_fragment(&mut bytes, 32);
        let second = append_fragment(&mut bytes, 64);
        let third = append_fragment(&mut bytes, 32);
        let fourth = append_fragment(&mut bytes, 64);
        assert_eq!(complete_reads(&bytes), [(0, INITIAL), (second, 128), (third, 96), (fourth, 96)]);
    }

    #[test]
    fn consecutive_growth_widens_one_read_and_a_plateau_clears_it() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        append_fragment(&mut bytes, 128);
        let second = append_fragment(&mut bytes, 256);
        let third = append_fragment(&mut bytes, 512);
        let fourth = append_fragment(&mut bytes, 512);
        let fifth = append_fragment(&mut bytes, 1024);
        let sixth = append_fragment(&mut bytes, 1024);
        assert_eq!(
            complete_reads(&bytes),
            [
                (0, INITIAL),
                (second, 192),
                (second + 256, SHORT_REFILL),
                (third, 640),
                (fourth, 1280),
                (fifth, 640),
                (fifth + 1024, SHORT_REFILL),
                (sixth, 1280),
            ]
        );
    }

    #[test]
    fn a_hit_during_growth_keeps_room_for_a_delayed_increase() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        for size in [128, 256, 512] {
            append_fragment(&mut bytes, size);
        }
        let fourth = append_fragment(&mut bytes, 1024);
        let fifth = append_fragment(&mut bytes, 1024);
        let sixth = append_fragment(&mut bytes, 1200);
        assert_eq!(complete_reads(&bytes)[4..], [(fourth, 1280), (fifth, WINDOW), (sixth, 1280)]);
    }

    #[test]
    fn compact_growth_boost_needs_a_refill_and_expires_on_a_plateau() {
        for (previous, needed, refill, next, learned) in [
            (160, 192, true, 320, 320),
            (160, 193, true, 640, 320),
            (160, 384, true, 768, 384),
            (160, 385, true, 416, 416),
            (160, 264, false, 288, 288),
            (224, 264, true, 448, 448),
        ] {
            let mut span = HeaderSpan { bytes: previous, ..HeaderSpan::default() };
            assert_eq!(span.predict(needed, refill), next);
            assert_eq!(span.predict(needed, false), learned);
        }
    }

    #[test]
    fn compact_tail_after_growth_trims_six_reads_before_the_normal_shrink() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        for size in [128, 256, 512, 1024, 1536] {
            append_fragment(&mut bytes, size);
        }
        let mut expected = vec![];
        for count in [WINDOW, 1568, INITIAL, INITIAL, INITIAL, INITIAL, INITIAL, INITIAL, 160] {
            expected.push((append_fragment(&mut bytes, 128), count));
        }
        assert!(complete_reads(&bytes).ends_with(&expected));
    }

    #[test]
    fn compact_tail_requires_a_ramp_and_never_expands_a_smaller_window() {
        let next_read = |sizes: &[u32]| {
            let mut bytes = boxes(&[b"ftyp", b"moov"]);
            for &size in sizes {
                append_fragment(&mut bytes, size);
            }
            append_fragment(&mut bytes, 12);
            complete_reads(&bytes).last().unwrap().1
        };
        // One increase, a plateau, and a noncompact group in the tail.
        assert_eq!(next_read(&[128, 1536, 128, 128]), 1568);
        assert_eq!(next_read(&[128, 256, 512, 1024, 1536, 1536, 128, 128]), 1568);
        assert_eq!(next_read(&[128, 256, 512, 1024, 1536, 185, 128, 128]), 1568);
        assert_eq!(next_read(&[12, 28, 60, 12, 12]), 128);
    }

    #[test]
    fn a_wide_return_after_growth_restores_the_span_without_another_ramp() {
        for compact in 1..=2 {
            let mut bytes = boxes(&[b"ftyp", b"moov"]);
            for size in [128, 256, 512, 1024, 1536] {
                append_fragment(&mut bytes, size);
            }
            for _ in 0..compact {
                append_fragment(&mut bytes, 128);
            }
            let wide = append_fragment(&mut bytes, 1536);
            let mut expected = vec![(wide, 1568)];
            if compact == 2 {
                expected = vec![(wide, INITIAL), (wide + 1536, SHORT_REFILL)];
            }
            for size in [128, 128, 1536] {
                expected.push((append_fragment(&mut bytes, size), 1568));
            }
            assert!(complete_reads(&bytes).ends_with(&expected));
        }
    }

    #[test]
    fn compact_tail_checks_the_entire_media_header_and_propagates_refill_errors() {
        check_compact_boundary(&[128, 256, 512, 1024, 1536, 128, 128], INITIAL);
    }

    fn check_compact_boundary(prefix: &[u32], on_hit: usize) {
        for (moof, extended) in [(184, false), (185, false), (176, true), (177, true)] {
            let mut bytes = boxes(&[b"ftyp", b"moov"]);
            for &size in prefix {
                append_fragment(&mut bytes, size);
            }
            let start = append_fragment(&mut bytes, moof);
            let header = start + moof as usize;
            let word = if extended {
                bytes[header..header + 4].copy_from_slice(&1u32.to_be_bytes());
                bytes[header + 8..header + 16].copy_from_slice(&4096u64.to_be_bytes());
                header + 8
            } else {
                header
            };
            let next = append_fragment(&mut bytes, 128);
            let mut expected = vec![(start, INITIAL)];
            if word + 8 > start + INITIAL {
                expected.extend([(word, SHORT_REFILL), (next, 1568)]);
            } else {
                expected.push((next, on_hit));
            }
            assert!(complete_reads(&bytes).ends_with(&expected));
            for (fail, _) in expected {
                let err = complete_prefix_at(bytes.len() as u64, |buf, at| {
                    let at = at as usize;
                    if at == fail {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    buf.copy_from_slice(&bytes[at..at + buf.len()]);
                    Ok(())
                });
                assert_eq!(err.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
            }
            for cut in header..=word + 8 {
                assert_eq!(positional(&bytes[..cut]).unwrap(), start as u64);
            }
        }
    }

    #[test]
    fn growth_prediction_respects_the_last_byte_and_read_errors() {
        check_growth_prediction(&[128, 256], 640, 1280, 1344);
        check_growth_prediction(&[128, 256, 512], 1280, WINDOW, WINDOW);
    }

    fn check_growth_prediction(prefix: &[u32], ahead: usize, on_hit: usize, on_miss: usize) {
        // Both a normal mdat and its extended size can straddle the edge.
        for (offset, extended) in [(8, false), (7, false), (16, true), (15, true)] {
            let mut bytes = boxes(&[b"ftyp", b"moov"]);
            for &size in prefix {
                append_fragment(&mut bytes, size);
            }
            let moof = ahead - offset;
            let start = append_fragment(&mut bytes, moof as u32);
            let header = start + moof;
            let last_word = if extended {
                bytes[header..header + 4].copy_from_slice(&1u32.to_be_bytes());
                bytes[header + 8..header + 16].copy_from_slice(&4096u64.to_be_bytes());
                header + 8
            } else {
                header
            };
            let next = append_fragment(&mut bytes, 1024);
            let reads = complete_reads(&bytes);
            let mut expected = vec![(start, ahead)];
            let missed = last_word + 8 > start + ahead;
            if missed {
                expected.push((last_word, SHORT_REFILL));
            }
            expected.push((next, if missed { on_miss } else { on_hit }));
            assert_eq!(reads[prefix.len() + 1..], expected);
            for cut in header..=header + 16 {
                assert_eq!(positional(&bytes[..cut]).unwrap(), start as u64);
            }
            for (fail, _) in expected {
                let err = complete_prefix_at(bytes.len() as u64, |buf, at| {
                    let start = at as usize;
                    if start == fail {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    buf.copy_from_slice(&bytes[start..start + buf.len()]);
                    Ok(())
                });
                assert_eq!(err.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
            }
        }
    }

    #[test]
    fn last_word_that_fits_and_first_jump_are_one_byte_apart() {
        for size in [2040, 2041] {
            let mut bytes = boxes(&[b"ftyp", b"moov"]);
            let first = append_fragment(&mut bytes, size);
            let second = append_fragment(&mut bytes, size);
            let reads = complete_reads(&bytes);
            if size == 2040 {
                assert_eq!(reads, [(0, INITIAL), (first + 2040, 2048), (second, 2048)]);
            } else {
                assert_eq!(reads, [(0, INITIAL), (first + 2041, 64), (second, 32), (second + 2041, 32)]);
            }
        }
    }

    #[test]
    fn extended_size_across_the_prediction_is_part_of_the_next_span() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        append_fragment(&mut bytes, 12);
        let second = bytes.len();
        bytes.extend(56u32.to_be_bytes());
        bytes.extend(b"moof");
        bytes.resize(second + 56, 0);
        bytes.extend(1u32.to_be_bytes());
        bytes.extend(b"mdat");
        bytes.extend(4096u64.to_be_bytes());
        bytes.resize(second + 56 + 4096, 0);
        let third = append_fragment(&mut bytes, 88);
        assert_eq!(complete_reads(&bytes), [(0, INITIAL), (second, 64), (second + 64, SHORT_REFILL), (third, 96)]);
        for cut in second + 56..=second + 72 {
            assert_eq!(positional(&bytes[..cut]).unwrap(), second as u64);
        }
    }

    fn extended_mdat_after_jump() -> (Vec<u8>, usize, usize) {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        append_fragment(&mut bytes, 128);
        let second = append_fragment(&mut bytes, 512);
        let header = second + 512;
        bytes[header..header + 4].copy_from_slice(&1u32.to_be_bytes());
        bytes[header + 8..header + 16].copy_from_slice(&4096u64.to_be_bytes());
        (bytes, second, header)
    }

    #[test]
    fn short_refill_covers_an_extended_mdat_and_stops_at_eof() {
        let (mut bytes, second, header) = extended_mdat_after_jump();
        let third = append_fragment(&mut bytes, 512);
        assert_eq!(complete_reads(&bytes), [(0, INITIAL), (second, 192), (header, SHORT_REFILL), (third, 544)]);
        for available in 0..=SHORT_REFILL + 1 {
            let mut refill = None;
            let end = complete_prefix_at((header + available) as u64, |buf, at| {
                let start = at as usize;
                if start == header {
                    refill = Some(buf.len());
                }
                buf.copy_from_slice(&bytes[start..start + buf.len()]);
                Ok(())
            })
            .unwrap();
            assert_eq!(end, second as u64);
            assert_eq!(refill, (available >= 8).then_some(available.min(SHORT_REFILL)));
        }
    }

    fn free_box(size: u32) -> Vec<u8> {
        let mut padding = size.to_be_bytes().to_vec();
        padding.extend(b"free");
        padding.resize(size as usize, 0);
        padding
    }

    #[test]
    fn small_padding_and_an_extended_mdat_fit_in_one_short_refill() {
        for padding in [boxes(&[b"free"; 4]), free_box(64)] {
            let (mut bytes, second, header) = extended_mdat_after_jump();
            bytes.splice(header..header, padding);
            assert_eq!(complete_reads(&bytes), [(0, INITIAL), (second, 192), (header, 80)]);
        }
    }

    #[test]
    fn extended_mdat_one_byte_past_the_short_refill_needs_the_size_word() {
        let (mut bytes, second, header) = extended_mdat_after_jump();
        bytes.splice(header..header, free_box(65));
        let size_word = header + 65 + 8;
        assert_eq!(complete_reads(&bytes), [(0, INITIAL), (second, 192), (header, SHORT_REFILL), (size_word, WINDOW)]);
        for cut in header..=size_word + 8 {
            assert_eq!(positional(&bytes[..cut]).unwrap(), second as u64);
        }
    }

    #[test]
    fn padding_outside_a_fragment_does_not_predict_a_media_header() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        append_fragment(&mut bytes, 128);
        let padding = bytes.len();
        bytes.extend(free_box(192));
        let second = append_fragment(&mut bytes, 512);
        assert_eq!(complete_reads(&bytes), [(0, INITIAL), (padding, 192), (second, WINDOW)]);
    }

    #[test]
    fn padding_in_the_prediction_uses_a_compact_refill() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        append_fragment(&mut bytes, 128);
        let second = append_fragment(&mut bytes, 160);
        // All three padding headers fit within 192 bytes, but the mdat does not.
        let padding = second + 160;
        bytes.splice(padding..padding, boxes(&[b"free", b"skip", b"free"]));
        let header = padding + 36;
        let third = append_fragment(&mut bytes, 512);
        assert_eq!(complete_reads(&bytes), [(0, INITIAL), (second, 192), (header, INITIAL), (third, 640)]);
        for cut in padding..=header + 8 {
            assert_eq!(positional(&bytes[..cut]).unwrap(), second as u64);
        }
        let err = complete_prefix_at(bytes.len() as u64, |buf, at| {
            let start = at as usize;
            if start == header {
                assert_eq!(buf.len(), INITIAL);
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            buf.copy_from_slice(&bytes[start..start + buf.len()]);
            Ok(())
        });
        assert_eq!(err.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn padding_miss_retires_only_the_padding_prediction() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        append_fragment(&mut bytes, 128);
        let second = append_fragment(&mut bytes, 160);
        let padding = second + 160;
        bytes.splice(padding..padding, free_box(32).into_iter().chain(free_box(192)));
        let third = append_fragment(&mut bytes, 352);
        let next = third + 352;
        bytes.splice(next..next, free_box(64));
        // Outgrow the widened prediction to exercise the media refill.
        let fourth = append_fragment(&mut bytes, 1664);
        assert_eq!(
            complete_reads(&bytes),
            [
                (0, INITIAL),
                (second, 192),
                (padding + 32, INITIAL),
                (padding + 224, WINDOW),
                (third, 416),
                (next + 64, WINDOW),
                (fourth, 1664),
                (fourth + 1664, SHORT_REFILL),
            ]
        );
    }

    #[test]
    fn packed_fragments_keep_the_full_refill_before_any_large_jump() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        for _ in 0..4 {
            append_sized_fragment(&mut bytes, 512, 136);
        }
        assert_eq!(complete_reads(&bytes), [(0, INITIAL), (24 + 512, WINDOW)]);
    }

    #[test]
    fn packed_refill_requires_a_nearby_payload_and_resets_on_a_jump() {
        for (gap, size) in [(2040, PACKED_WINDOW), (2041, 576)] {
            let mut bytes = boxes(&[b"ftyp", b"moov"]);
            for _ in 0..3 {
                append_sized_fragment(&mut bytes, 512, 136);
            }
            append_sized_fragment(&mut bytes, 512, gap);
            let fifth = append_fragment(&mut bytes, 512);
            let sixth = append_fragment(&mut bytes, 512);
            let next = if gap == 2040 { 576 } else { 544 };
            assert_eq!(complete_reads(&bytes), [(0, INITIAL), (536, WINDOW), (fifth, size), (sixth, next)]);
        }
    }

    #[test]
    fn packed_refill_covers_complete_words_and_propagates_errors() {
        let mut prefix = boxes(&[b"ftyp", b"moov"]);
        for _ in 0..4 {
            append_sized_fragment(&mut prefix, 512, 136);
        }
        // The next moof is 2,041 bytes past the mdat header, but its
        // entire first word still fits in the coalesced window.
        let start = append_sized_fragment(&mut prefix, 2039, 2041);
        for moof in [8, 9] {
            let mut bytes = prefix.clone();
            append_sized_fragment(&mut bytes, moof, 64);
            let mut expected = vec![(0, INITIAL), (536, WINDOW), (start, PACKED_WINDOW)];
            if moof == 9 {
                expected.push((start + PACKED_WINDOW - 7, 64));
            }
            assert_eq!(complete_reads(&bytes), expected);
            let error = complete_prefix_at(bytes.len() as u64, |buf, at| {
                let offset = at as usize;
                if offset == start {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                buf.copy_from_slice(&bytes[offset..offset + buf.len()]);
                Ok(())
            });
            assert_eq!(error.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        }
    }

    #[test]
    fn a_large_moof_does_not_predict_large_payloads() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        let first = append_sized_fragment(&mut bytes, 3072, 24);
        let second = append_fragment(&mut bytes, 512);
        assert_eq!(complete_reads(&bytes), [(0, INITIAL), (first + 3072, 64), (second + 512, WINDOW)]);
    }

    #[test]
    fn intervening_box_after_a_short_refill_restores_the_full_window() {
        let mut bytes = boxes(&[b"ftyp", b"moov"]);
        append_fragment(&mut bytes, 128);
        let second = append_fragment(&mut bytes, 512);
        let free = second + 512;
        // One byte of the mdat header falls outside the short refill.
        bytes.splice(free..free, free_box(73));
        // The intervening box costs one extra read. The next large
        // payload jump must not re-enable speculative short refills.
        let third = append_fragment(&mut bytes, 1536);
        assert_eq!(
            complete_reads(&bytes),
            [
                (0, INITIAL),
                (second, 192),
                (free, SHORT_REFILL),
                (free + 73, WINDOW),
                (third, 608),
                (third + 1536, WINDOW)
            ]
        );
    }

    #[test]
    fn a_straddling_header_grows_the_prediction_up_to_the_cap() {
        for (span, grown) in [(256usize, 512usize), (1536, 2048)] {
            let mut bytes = boxes(&[b"ftyp", b"moov"]);
            append_fragment(&mut bytes, (span - 24 - 8) as u32);
            let second = append_fragment(&mut bytes, (span - 7) as u32);
            let header = second + span - 7;
            let third = append_fragment(&mut bytes, (grown - 8) as u32);
            for cut in header..=header + 16 {
                assert_eq!(positional(&bytes[..cut]).unwrap(), second as u64);
            }
            assert_eq!(
                complete_reads(&bytes),
                [(0, INITIAL), (span - 8, 2048), (second, span), (header, SHORT_REFILL), (third, grown)]
            );
        }
    }

    #[test]
    fn every_cut_point_ends_at_a_complete_fragment() {
        let bytes = boxes(&[b"ftyp", b"moov", b"moof", b"mdat", b"moof", b"mdat", b"moof", b"mdat"]);
        for n in 0..=bytes.len() {
            let end = complete_prefix(&mut Cursor::new(&bytes[..n])).ok();
            let expected = match n {
                0..48 => None,
                48..72 => Some(48),
                72..96 => Some(72),
                _ => Some(96),
            };
            assert_eq!(end, expected, "cut at {n}");
            assert_eq!(positional(&bytes[..n]).ok(), expected, "positional cut at {n}");
        }
    }

    #[test]
    fn headers_and_extended_sizes_can_straddle_a_refill() {
        // Four 8-byte boxes leave room to straddle the first window.
        // Four 48-byte boxes put the next moof at the start of the refill.
        for (size, limit) in [(8usize, INITIAL), (48, INITIAL + WINDOW)] {
            let mut init = Vec::new();
            for kind in [b"ftyp", b"moov", b"moof", b"mdat"] {
                init.extend((size as u32).to_be_bytes());
                init.extend_from_slice(kind);
                init.resize(init.len() + size - 8, 0);
            }
            let prefix = init.len();
            for offset in limit - 16..=limit + 1 {
                let mut bytes = init.clone();
                bytes.extend(((offset - prefix) as u32).to_be_bytes());
                bytes.extend(b"moof");
                bytes.resize(offset, 0);
                bytes.extend(1u32.to_be_bytes());
                bytes.extend(b"mdat");
                bytes.extend(20u64.to_be_bytes());
                bytes.extend([0; 4]);
                for n in offset..=bytes.len() {
                    let expected = if n == bytes.len() { n } else { prefix };
                    assert_eq!(positional(&bytes[..n]).unwrap(), expected as u64, "header at {offset}, cut at {n}");
                }
            }
        }
    }

    #[test]
    fn positional_reads_skip_huge_payloads_and_propagate_refill_errors() {
        let mut init = boxes(&[b"ftyp", b"moov", b"moof"]);
        init.extend(1u32.to_be_bytes());
        init.extend(b"mdat");
        let next = u64::MAX - 24;
        init.extend((next - 36).to_be_bytes());
        let tail = boxes(&[b"moof", b"mdat"]);
        for fail in [false, true] {
            let mut reads = vec![];
            let result = complete_prefix_at(u64::MAX, |buf, at| {
                reads.push((at, buf.len()));
                match at {
                    0 => buf[..init.len()].copy_from_slice(&init),
                    _ if at != next => panic!("unexpected read at {at}"),
                    _ if fail => return Err(io::ErrorKind::UnexpectedEof.into()),
                    _ => buf.copy_from_slice(&tail),
                }
                Ok(())
            });
            assert_eq!(reads, [(0, INITIAL), (next, 24)]);
            if fail {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
            } else {
                assert_eq!(result.unwrap(), u64::MAX);
            }
        }
    }

    #[test]
    fn classic_and_extended_sizes_require_complete_payloads() {
        for kinds in [[b"ftyp", b"mdat", b"moov"], [b"ftyp", b"moov", b"mdat"]] {
            let bytes = boxes(&kinds);
            assert_eq!(complete_prefix(&mut Cursor::new(bytes)).unwrap(), 36);
        }
        let mut bytes = boxes(&[b"ftyp", b"moov", b"moof"]);
        bytes.extend(1u32.to_be_bytes());
        bytes.extend(b"mdat");
        for size in [0, 3, 15, 21, u64::MAX] {
            let mut broken = bytes.clone();
            broken.extend(size.to_be_bytes());
            broken.extend([0; 4]);
            assert!(positional(&broken).is_err());
            assert!(complete_prefix(&mut Cursor::new(broken)).is_err());
        }
        bytes.extend(20u64.to_be_bytes());
        bytes.extend([0; 4]);
        assert_eq!(complete_prefix(&mut Cursor::new(bytes)).unwrap(), 56);
    }

    #[test]
    fn malformed_boxes_never_advance_or_loop() {
        for kinds in
            [&[b"moov", b"mdat"][..], &[b"ftyp", b"moof", b"mdat"], &[b"ftyp", b"moov", b"moof", b"moof", b"mdat"]]
        {
            assert!(complete_prefix(&mut Cursor::new(boxes(kinds))).is_err());
        }
        for size in [0, 1, 2, 7, u32::MAX] {
            let mut bytes = boxes(&[b"ftyp", b"moov", b"moof", b"mdat", b"free"]);
            bytes[48..52].copy_from_slice(&size.to_be_bytes());
            assert_eq!(positional(&bytes).unwrap(), 48);
            assert_eq!(complete_prefix(&mut Cursor::new(bytes)).unwrap(), 48);
        }
    }

    #[test]
    fn reopening_and_retrying_a_torn_write_is_idempotent() {
        let scratch = Scratch::new();
        let mut d = scratch.draft();
        fs::write(d.pending(), b"first").unwrap();
        let first = d.seal().unwrap();
        let mut bytes = boxes(&[b"ftyp", b"moov", b"moof", b"mdat", b"moof", b"mdat"]);
        bytes.pop();
        fs::write(d.pending(), &bytes).unwrap();
        let mut reopened = Draft::open(d.dir.clone()).unwrap();
        assert_eq!(reopened.profile(), 3);
        assert!(reopened.recover(|_| false).is_err());
        assert_eq!(fs::read(d.pending()).unwrap(), bytes);
        assert!(reopened.recover(|p| fs::metadata(p).unwrap().len() == 48).unwrap());
        assert!(!reopened.recover(|_| unreachable!()).unwrap());
        let paths = Draft::open(d.dir.clone()).unwrap().paths().collect::<Vec<_>>();
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0], first);
        assert_eq!(fs::read(&paths[1]).unwrap(), bytes[..48]);
    }

    #[test]
    fn a_late_writer_cannot_be_sealed_or_classed_as_a_broken_tail() {
        let scratch = Scratch::new();
        let mut d = scratch.draft();
        for cut in [false, true] {
            let pending = d.pending();
            let mut bytes = boxes(&[b"ftyp", b"moov", b"moof", b"mdat"]);
            if cut {
                bytes.push(0);
            }
            fs::write(&pending, &bytes).unwrap();
            let error = d
                .recover(|_| {
                    bytes.push(1);
                    fs::write(&pending, &bytes).unwrap();
                    true
                })
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
            assert_eq!(fs::read(pending).unwrap(), bytes);
            assert_eq!(d.paths().len(), 0);
        }
    }

    #[test]
    fn complete_pending_is_validated_and_sealed_once() {
        let scratch = Scratch::new();
        let mut d = scratch.draft();
        fs::write(d.pending(), boxes(&[b"ftyp", b"moov", b"mdat"])).unwrap();
        assert!(d.recover(|_| false).is_err());
        let pending = d.pending();
        assert!(d.recover(|path| path == pending).unwrap());
        assert_eq!(d.paths().len(), 1);
        assert!(d.seal().is_err());
    }

    #[test]
    fn reject_missing_segment_and_unrelated_folder() {
        let scratch = Scratch::new();
        assert!(Draft::create(&scratch.0, "../movie", 0).is_err());
        assert!(Draft::open(scratch.0.clone()).is_err());
        let d = scratch.draft();
        fs::write(d.segment(1), b"second").unwrap();
        assert!(Draft::open(d.dir.clone()).is_err());
        fs::write(d.dir.join("profile"), b"not a recording").unwrap();
        assert!(Draft::open(d.dir.clone()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn reject_symlinks_and_leave_the_target_alone() {
        let scratch = Scratch::new();
        let mut d = scratch.draft();
        let other = scratch.0.join("elsewhere");
        fs::write(&other, b"unchanged").unwrap();
        std::os::unix::fs::symlink(&other, d.pending()).unwrap();
        assert!(d.recover(|_| true).is_err());
        assert!(d.seal().is_err());
        assert_eq!(fs::read(other).unwrap(), b"unchanged");
    }

    #[test]
    fn rejected_tail_and_unrelated_files_survive_cleanup() {
        let scratch = Scratch::new();
        let mut d = scratch.draft();
        fs::write(d.pending(), b"bad").unwrap();
        assert!(d.keep_rejected_tail().is_err());
        fs::write(d.pending(), b"good").unwrap();
        d.seal().unwrap();
        fs::write(d.pending(), b"bad").unwrap();
        d.keep_rejected_tail().unwrap();
        let dir = d.dir.clone();
        fs::write(dir.join("mine"), b"extra").unwrap();
        d.clean();
        assert_eq!(fs::read(dir.join("incomplete.mp4")).unwrap(), b"bad");
        assert!(dir.join("mine").exists());
    }

    #[test]
    fn name_collision_and_late_race_cannot_clobber_existing_files() {
        let scratch = Scratch::new();
        let mut d = scratch.draft();
        fs::write(d.pending(), b"good").unwrap();
        let source = d.seal().unwrap();
        let old = d.destination();
        fs::write(&old, b"old").unwrap();
        let orphan = sidecar_path(&d.destination());
        fs::write(&orphan, b"old events").unwrap();
        let race = d.destination();
        fs::write(&race, b"race").unwrap();
        assert!(publish(&source, &race).is_err());
        assert_eq!(fs::read(&race).unwrap(), b"race");
        let dest = d.destination();
        publish(&source, &dest).unwrap();
        d.clean();
        assert_eq!(fs::read(old).unwrap(), b"old");
        assert_eq!(fs::read(orphan).unwrap(), b"old events");
        assert_eq!(fs::read(dest).unwrap(), b"good");
    }

    #[test]
    fn click_offsets_skip_missing_logs_and_clip_at_actual_boundaries() {
        let scratch = Scratch::new();
        let mut d = scratch.draft();
        let geometry = RecordingGeometry {
            displays: vec![],
            display_id: 1,
            capture_frame: Rect::new(0.0, 0.0, 50.0, 50.0),
            video_width: 100,
            video_height: 100,
        };
        for i in 0..3 {
            fs::write(d.pending(), b"video").unwrap();
            let segment = d.seal().unwrap();
            if i != 1 {
                let clicks = [0.25, 2.0].map(|host_time| RawClick {
                    host_time,
                    point: Point::new(2.0, 3.0),
                    button: MouseButton::Left,
                    click_count: 1,
                    modifiers: Modifiers::default(),
                    app: AppContext::default(),
                });
                let log = EventLog::build(&segment, &geometry, 0.0, 3.0, &clicks);
                fs::write(sidecar_path(&segment), log.to_json()).unwrap();
            }
        }
        let dest = d.destination();
        for bad in [&[0.0][..], &[0.0, 1.0, 0.0, 2.0], &[0.0, 1.0, f64::NAN, 3.0]] {
            assert!(d.event_log(&dest, bad).is_none());
        }
        let merged = d.event_log(&dest, &[0.0, 1.0, 3.5, 4.5]).unwrap();
        assert_eq!(merged.recording.duration, 4.5);
        assert_eq!(merged.recording.movie, "Movie 录屏.mp4");
        assert_eq!(merged.clicks.iter().map(|c| c.t).collect::<Vec<_>>(), [0.25, 3.75]);
    }
}
