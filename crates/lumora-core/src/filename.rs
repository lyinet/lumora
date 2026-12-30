//! Output file naming from user templates.
//!
//! Tokens (case-sensitive):
//!
//! | token      | example      |
//! |------------|--------------|
//! | `{date}`   | `2026-11-15` |
//! | `{time}`   | `04.30.12`   |
//! | `{YYYY}` `{MM}` `{DD}` | `2026` `11` `15` |
//! | `{hh}` `{mm}` `{ss}`   | `04` `30` `12`   |
//! | `{kind}`   | `Screenshot` / `Recording` |
//!
//! The default template yields `Lumora 2026-11-15 at 04.30.12.png`, mirroring
//! macOS's own naming (dots in the time because `:` is not allowed in Finder).
//! The date/time parts are passed in by the caller (the app reads them from
//! the system calendar in the user's time zone). Only `screenshot_path_on_disk`
//! needs access to the filesystem.

use std::fmt::Write;
use std::path::{Path, PathBuf};

pub const DEFAULT_TEMPLATE: &str = "Lumora {date} at {time}";

/// Local wall-clock time components.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTimeParts {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// What kind of capture is being named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureKind {
    Screenshot,
    Recording,
}

impl CaptureKind {
    pub fn extension(self) -> &'static str {
        match self {
            CaptureKind::Screenshot => "png",
            CaptureKind::Recording => "mp4",
        }
    }
    fn word(self) -> &'static str {
        match self {
            CaptureKind::Screenshot => "Screenshot",
            CaptureKind::Recording => "Recording",
        }
    }
}

const DEFAULT_STEM_LEN: usize = "Lumora 0000-00-00 at 00.00.00".len();

// Leave room for numbering, the extension and the longer document suffix.
const MAX_STEM_BYTES: usize = 240;
const LAST_NUMBER: u32 = 9_999;

// Keep the usual formatting rules for wider fields and signed years.
#[inline]
fn push_pair(out: &mut String, n: u32) {
    if n > 99 {
        write!(out, "{n}").expect("writing to a String");
        return;
    }
    out.push(char::from(b'0' + (n / 10) as u8));
    out.push(char::from(b'0' + (n % 10) as u8));
}

#[inline]
fn push_year(out: &mut String, year: i32) {
    if (0..=9999).contains(&year) {
        push_pair(out, year as u32 / 100);
        push_pair(out, year as u32 % 100);
    } else {
        write!(out, "{year:04}").expect("writing to a String");
    }
}

#[inline]
fn push_date(out: &mut String, t: &DateTimeParts) {
    push_year(out, t.year);
    out.push('-');
    push_pair(out, t.month);
    out.push('-');
    push_pair(out, t.day);
}

#[inline]
fn push_time(out: &mut String, t: &DateTimeParts) {
    push_pair(out, t.hour);
    out.push('.');
    push_pair(out, t.minute);
    out.push('.');
    push_pair(out, t.second);
}

fn push_default_stem(out: &mut String, t: &DateTimeParts) {
    out.push_str("Lumora ");
    push_date(out, t);
    out.push_str(" at ");
    push_time(out, t);
}

/// Expand `template` into a file stem (no extension). The result is
/// sanitised for Finder: `/` and `:` become `-`, control characters are
/// dropped, and leading dots are removed so files are never hidden.
pub fn render(template: &str, t: &DateTimeParts, kind: CaptureKind) -> String {
    let mut stem = String::with_capacity(template.len().max(DEFAULT_STEM_LEN));
    push_stem(&mut stem, template, t, kind);
    stem
}

#[inline]
fn push_stem(out: &mut String, template: &str, t: &DateTimeParts, kind: CaptureKind) {
    if template == DEFAULT_TEMPLATE {
        push_default_stem(out, t);
    } else {
        push_custom_stem(out, template, t, kind);
    }
}

fn push_custom_stem(out: &mut String, template: &str, t: &DateTimeParts, kind: CaptureKind) {
    fn literal(out: &mut String, text: &str) {
        out.extend(text.chars().filter(|c| !c.is_control()).map(|c| if c == '/' || c == ':' { '-' } else { c }));
    }

    // Split at every opening brace so an unknown or unfinished token cannot
    // hide a later valid one. Only literal text needs Finder sanitisation.
    let start = out.len();
    let mut parts = template.split('{');
    literal(out, parts.next().unwrap());
    for part in parts {
        let (field, rest) = part.split_once('}').unwrap_or(("", part));
        match field {
            "date" => push_date(out, t),
            "time" => push_time(out, t),
            "YYYY" => push_year(out, t.year),
            "MM" => push_pair(out, t.month),
            "DD" => push_pair(out, t.day),
            "hh" => push_pair(out, t.hour),
            "mm" => push_pair(out, t.minute),
            "ss" => push_pair(out, t.second),
            "kind" => out.push_str(kind.word()),
            _ => {
                out.push('{');
                literal(out, part);
                continue;
            }
        }
        literal(out, rest);
    }

    // Trim only the appended stem. The directory can contain dots, spaces
    // and non-ASCII characters and must survive byte-for-byte.
    let stem = &out[start..];
    let trimmed = stem.trim_start().trim_start_matches('.').trim_start();
    let skip = stem.len() - trimmed.len();
    let mut len = trimmed.trim_end().len().min(MAX_STEM_BYTES);
    while !trimmed.is_char_boundary(len) {
        len -= 1;
    }
    out.truncate(start + skip + len);
    if skip != 0 {
        out.drain(start..start + skip);
    }
    if len == 0 {
        push_default_stem(out, t);
    }
}

/// Build a path in `dir` that does not exist yet, appending ` (2)`, ` (3)`…
/// when needed. `exists` is injected for testability; pass
/// `|p| p.exists()` in production.
pub fn unique_path(dir: &Path, stem: &str, ext: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    // Build the first candidate in one allocation. Append the suffix
    // literally so a dotted stem keeps its seconds field.
    let mut first = PathBuf::with_capacity(dir.as_os_str().len() + stem.len() + ext.len() + 2);
    first.push(dir);
    first.push(stem);
    first.as_mut_os_string().push(".");
    first.as_mut_os_string().push(ext);
    if !exists(&first) {
        return first;
    }
    (2..=LAST_NUMBER).map(|n| dir.join(format!("{stem} ({n}).{ext}"))).find(|p| !exists(p)).unwrap_or(first)
}

/// Check both the screenshot and its matching document for name conflicts.
/// Like [`unique_path`], return the original candidate if all numbers are taken.
pub fn unique_screenshot_path(
    dir: &Path,
    template: &str,
    t: &DateTimeParts,
    exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    screenshot_path_with(dir, template, t, exists, |_| None)
}

/// Pick a screenshot and document pair in the save directory. For a frequently
/// reused name, skip exact matches found in one bounded directory scan.
pub fn screenshot_path_on_disk(dir: &Path, template: &str, t: &DateTimeParts) -> PathBuf {
    screenshot_path_with(dir, template, t, Path::exists, |stem| occupied_numbers(dir, stem))
}

// A timestamped capture rarely needs even a second candidate. Only look at
// directory entries after a long run of conflicts (e.g. a fixed template).
const DIRECT_PROBES: u32 = 8;
const SCAN_BATCH: usize = 256;
const MIN_NEW_SLOTS: usize = SCAN_BATCH / 8;
const DENSE_BATCH: usize = SCAN_BATCH / 2;
const REGULAR_SCAN: usize = 4 * SCAN_BATCH;
const NUMBER_SLOTS: usize = REGULAR_SCAN + SCAN_BATCH;
const _: () = assert!(DIRECT_PROBES + (NUMBER_SLOTS as u32) < LAST_NUMBER);

// Remember a full scan's worth of consecutive numbers in 160 bytes. A missing
// bit (including beyond the window) always falls back to a real pair check.
#[derive(Default)]
struct OccupiedNumbers([u64; NUMBER_SLOTS.div_ceil(64)]);

impl OccupiedNumbers {
    fn insert(&mut self, index: usize) {
        self.0[index / 64] |= 1 << (index % 64);
    }

    fn contains(&self, index: usize) -> bool {
        self.0.get(index / 64).is_some_and(|word| word & (1 << (index % 64)) != 0)
    }

    fn count(&self) -> usize {
        self.0.iter().map(|word| word.count_ones() as usize).sum()
    }
}

#[cold]
fn occupied_numbers(dir: &Path, stem: &str) -> Option<OccupiedNumbers> {
    use crate::lumora_doc::{pair_taken, EXTENSION};

    // Most short runs end well before #64. If it exists, look for evidence
    // halfway there too, allowing a single gap at #32. These probes only
    // decide whether to scan, never which numbers to skip.
    let occupied = |n| pair_taken(&dir.join(format!("{stem} ({n}).png")), Path::exists);
    if !occupied(64) || !(occupied(32) || occupied(33)) {
        return None;
    }
    let entries = dir.read_dir().ok()?;
    let slots = entries.map(|entry| {
        let entry = entry.ok()?;
        let name = entry.file_name();
        let tail = name.to_str()?.strip_prefix(stem)?;
        let (suffix, ext) = tail.rsplit_once('.')?;
        if ext != "png" && ext != EXTENSION {
            return None;
        }
        let digits = suffix.strip_prefix(" (")?.strip_suffix(')')?;
        // Accept only the exact spelling emitted by the numbering loop.
        if digits.starts_with(['0', '+']) {
            return None;
        }
        let index = digits.parse::<u32>().ok()?.checked_sub(DIRECT_PROBES + 1)? as usize;
        // Leave symlinks (including dangling links) and unknown types for
        // the regular pair checks.
        (index < NUMBER_SLOTS && entry.file_type().ok()?.is_file()).then_some(index)
    });
    Some(scan_slots(slots, occupied))
}

fn scan_slots(slots: impl Iterator<Item = Option<usize>>, mut occupied: impl FnMut(u32) -> bool) -> OccupiedNumbers {
    let mut taken = OccupiedNumbers::default();
    let mut previous = 0;
    // Even unrelated entries and read errors spend the scan budget.
    let mut slots = slots.peekable();
    for read in 1..=NUMBER_SLOTS {
        let Some(slot) = slots.next() else { break };
        if let Some(index) = slot {
            taken.insert(index);
        }
        if read % SCAN_BATCH != 0 || read == NUMBER_SLOTS {
            continue;
        }

        // A PNG and its document count once, even across batches.
        let distinct = taken.count();
        let fresh = distinct - previous;
        // The first batch can include the directly probed names. Only a
        // dense fourth batch can justify scanning a fifth.
        let minimum = match read {
            SCAN_BATCH => MIN_NEW_SLOTS - DIRECT_PROBES as usize,
            REGULAR_SCAN => DENSE_BATCH,
            _ => MIN_NEW_SLOTS,
        };
        if fresh < minimum {
            break;
        }
        previous = distinct;

        // Check holes in any order. Even for a dense run, confirm it
        // continues before spending the extra batch on unrelated files.
        let next = (0..distinct).find(|&index| !taken.contains(index)).unwrap_or(distinct);
        if next == distinct {
            if fresh >= DENSE_BATCH && read < REGULAR_SCAN {
                continue;
            }
            // At EOF or with the next exact match already in hand, avoid
            // another path lookup. The peek counts toward the next batch.
            match slots.peek() {
                None => break,
                Some(&Some(index)) if index == next => continue,
                _ => {}
            }
        }
        // This probe controls scanning only. Never mark a slot with it.
        if !occupied(DIRECT_PROBES + 1 + next as u32) {
            break;
        }
    }
    taken
}

fn screenshot_path_with(
    dir: &Path,
    template: &str,
    t: &DateTimeParts,
    exists: impl Fn(&Path) -> bool,
    scan: impl Fn(&str) -> Option<OccupiedNumbers>,
) -> PathBuf {
    use crate::lumora_doc::{pair_taken, EXTENSION};

    let png = CaptureKind::Screenshot.extension();
    let general = || {
        let stem = render(template, t, CaptureKind::Screenshot);
        unique_path(dir, &stem, png, |p| pair_taken(p, &exists))
    };
    // Unix joins the sanitised name with a single separator when needed.
    // Use PathBuf for other platforms and non-UTF-8 directories. Keep
    // oversized templates out of the storage retained by the final path.
    let Some(prefix) = dir.to_str() else { return general() };
    if !cfg!(unix) || template.len() > MAX_STEM_BYTES {
        return general();
    }
    let capacity = prefix.len() + template.len().max(DEFAULT_STEM_LEN) + " (9999)".len() + EXTENSION.len() + 2;
    let mut file = String::with_capacity(capacity);
    file.push_str(prefix);
    if !prefix.is_empty() && !prefix.ends_with('/') {
        file.push('/');
    }
    let stem_start = file.len();
    push_stem(&mut file, template, t, CaptureKind::Screenshot);
    let stem_end = file.len();
    // `Path::with_extension` treats a basename made only of dots specially.
    // For the single-dot stem, `..png` pairs with `..`, so the direct
    // `<stem>.lumora` probe below would not preserve the document rule.
    if &file[stem_start..stem_end] == "." {
        return general();
    }
    // Keep the directory and stem intact across same-second captures.
    // Only the number and extension change between probes.
    let mut n = 1;
    let mut taken = None;
    loop {
        file.push('.');
        let ext_start = file.len();
        let mut probe = |ext: &str| {
            file.truncate(ext_start);
            file.push_str(ext);
            exists(Path::new(&file))
        };
        if !probe(png) && !probe(EXTENSION) {
            file.truncate(ext_start);
            break;
        }

        file.truncate(stem_end);
        if n == LAST_NUMBER {
            // All numbers are taken. Restore the original, unnumbered PNG.
            file.push('.');
            break;
        }
        if n == DIRECT_PROBES {
            taken = scan(&file[stem_start..]);
        }
        // Slot zero describes the next candidate after the direct probes.
        // Never infer that an unseen name is free. Probe it and its document.
        if let Some(slots) = &taken {
            while slots.contains((n - DIRECT_PROBES) as usize) {
                n += 1;
            }
        }
        n += 1;
        file.push_str(" (");
        if n < 10 {
            file.push(char::from(b'0' + n as u8));
        } else {
            push_pair(&mut file, n);
        }
        file.push(')');
    }
    file.push_str(png);
    file.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: DateTimeParts = DateTimeParts { year: 2026, month: 11, day: 15, hour: 4, minute: 30, second: 12 };

    #[test]
    fn default_template_matches_spec() {
        assert_eq!(render(DEFAULT_TEMPLATE, &T, CaptureKind::Screenshot), "Lumora 2026-11-15 at 04.30.12");
    }

    #[test]
    fn default_matches_full_template_expansion() {
        // A leading space takes the general path and is trimmed afterwards.
        let expanded = format!(" {DEFAULT_TEMPLATE}");
        for t in [
            T,
            DateTimeParts { year: 1, hour: 0, ..T },
            DateTimeParts { year: 900, month: 9, day: 10, hour: 0, minute: 1, second: 99 },
            DateTimeParts { year: 9999, month: 99, day: 99, hour: 99, minute: 99, second: 99 },
            DateTimeParts { year: -1, ..T },
            DateTimeParts { year: 10_000, ..T },
            DateTimeParts { second: 100, ..T },
            DateTimeParts { year: i32::MIN, day: u32::MAX, ..T },
        ] {
            for kind in [CaptureKind::Screenshot, CaptureKind::Recording] {
                assert_eq!(render(DEFAULT_TEMPLATE, &t, kind), render(&expanded, &t, kind));
                assert_eq!(render("...", &t, kind), render(DEFAULT_TEMPLATE, &t, kind));
            }
        }
    }

    #[test]
    fn all_tokens() {
        assert_eq!(
            render("{kind}_{YYYY}{MM}{DD}-{hh}{mm}{ss}", &T, CaptureKind::Recording),
            "Recording_20261115-043012"
        );
    }

    #[test]
    fn custom_fields_keep_unknown_braces_and_sanitise_literals_after_matching() {
        let template = " ..{{kind}}/{YY}:{mm}{mm}{} {h\nh} {open{date} {time}} {";
        assert_eq!(
            render(template, &T, CaptureKind::Screenshot),
            "{Screenshot}-{YY}-3030{} {hh} {open2026-11-15 04.30.12} {"
        );
    }

    #[test]
    fn custom_names_trim_before_truncating_at_a_character_boundary() {
        for (len, suffix) in [(236, "📷"), (237, ""), (239, ""), (240, "")] {
            let prefix = "a".repeat(len);
            let template = format!("\u{3000}...  {prefix}📷{{kind}} ");
            assert_eq!(render(&template, &T, CaptureKind::Recording), format!("{prefix}{suffix}"));
        }
    }

    #[test]
    fn custom_fields_preserve_wide_numbers_and_signed_years() {
        let t = DateTimeParts { year: -1, month: 100, second: u32::MAX, ..T };
        assert_eq!(
            render("{date} {time} {YYYY} {MM} {ss}", &t, CaptureKind::Recording),
            "-001-100-15 04.30.4294967295 -001 100 4294967295"
        );
    }

    #[test]
    fn sanitises() {
        assert_eq!(render("..a/b:c\n", &T, CaptureKind::Screenshot), "a-b-c");
        assert_eq!(render("...", &T, CaptureKind::Screenshot), "Lumora 2026-11-15 at 04.30.12");
        assert!(render(&"x".repeat(500), &T, CaptureKind::Screenshot).len() <= 240);
    }

    #[test]
    fn unique_paths() {
        let dir = Path::new("/caps");
        let taken = [PathBuf::from("/caps/a.png"), PathBuf::from("/caps/a (2).png")];
        let p = unique_path(dir, "a", "png", |p| taken.iter().any(|t| t == p));
        assert_eq!(p, PathBuf::from("/caps/a (3).png"));
        assert_eq!(unique_path(dir, "b", "mp4", |_| false), PathBuf::from("/caps/b.mp4"));
        assert_eq!(CaptureKind::Recording.extension(), "mp4");
    }

    #[test]
    fn first_candidate_preserves_the_entire_stem() {
        for dir in ["", "/caps", "/截图/"] {
            for stem in ["", "capture", "Lumora 2026-11-15 at 04.30.12", "画面.一"] {
                let dir = Path::new(dir);
                let expected = dir.join(format!("{stem}.png"));
                let actual = unique_path(dir, stem, "png", |_| false);
                assert_eq!(actual.as_os_str(), expected.as_os_str());
            }
        }
    }

    #[test]
    fn screenshot_name_matches_render_and_join() {
        for dir in ["", ".", "/", "caps", "/截图/相片//", "/folder.with.dots"] {
            let dir = Path::new(dir);
            for template in [DEFAULT_TEMPLATE, "{kind} {hh}:{mm}.{ss}", "图.像", "..."] {
                for t in [T, DateTimeParts { year: -1, ..T }, DateTimeParts { year: 10_000, day: u32::MAX, ..T }] {
                    let stem = render(template, &t, CaptureKind::Screenshot);
                    let expected = dir.join(format!("{stem}.png"));
                    let actual = unique_screenshot_path(dir, template, &t, |_| false);
                    assert_eq!(actual.as_os_str(), expected.as_os_str());

                    let doc = crate::lumora_doc::doc_path_for(&expected);
                    let next = unique_screenshot_path(dir, template, &t, |p| p == doc);
                    assert_eq!(next.as_os_str(), dir.join(format!("{stem} (2).png")).as_os_str());
                }
            }
        }
    }

    #[test]
    fn custom_screenshot_trims_only_the_stem_and_checks_the_truncated_sidecar() {
        let dir = Path::new(" .相片 /...//");
        // The template fits in 240 bytes, but its expanded stem does not.
        let template = format!(" ...  {}📷", "{kind}".repeat(24));
        let stem = "Screenshot".repeat(24);
        let doc = dir.join(format!("{stem}.lumora"));
        let path = unique_screenshot_path(dir, &template, &T, |p| p.as_os_str() == doc.as_os_str());
        assert_eq!(path.as_os_str(), dir.join(format!("{stem} (2).png")).as_os_str());
    }

    #[test]
    fn dot_stem_uses_the_same_document_pairing_as_unique_path() {
        let dir = Path::new("");
        let image = Path::new("..png");
        let document = crate::lumora_doc::doc_path_for(image);
        assert_eq!(document, Path::new(".."));
        let path = unique_screenshot_path(dir, " .. .", &T, |p| p == document);
        assert_eq!(path, Path::new(". (2).png"));
    }

    #[test]
    fn screenshot_checks_the_document_only_when_the_png_is_free() {
        use std::cell::RefCell;

        let dir = Path::new("shots");
        let seen = RefCell::new(Vec::new());
        let name = |suffix: &str| dir.join(format!("Lumora 2026-11-15 at 04.30.12{suffix}"));
        for (taken, probes) in [
            ([".png", " (2).lumora"], [".png", " (2).png", " (2).lumora", " (3).png", " (3).lumora"]),
            ([".lumora", " (2).png"], [".png", ".lumora", " (2).png", " (3).png", " (3).lumora"]),
        ] {
            let taken = taken.map(name);
            let path = unique_screenshot_path(dir, DEFAULT_TEMPLATE, &T, |p| {
                seen.borrow_mut().push(p.to_path_buf());
                taken.iter().any(|q| q == p)
            });
            assert_eq!(path, name(" (3).png"));
            assert_eq!(seen.take(), probes.map(name));
        }
    }

    #[test]
    fn screenshot_retries_preserve_the_stem_through_the_last_number() {
        let dir = Path::new("相片//");
        let stem = "图.".repeat(60);
        let last = dir.join(format!("{stem} (9999).png"));
        let last_doc = last.with_extension("lumora");
        let expected = (1..=9999).flat_map(|n| {
            let name = if n == 1 { stem.clone() } else { format!("{stem} ({n})") };
            [dir.join(format!("{name}.png")), dir.join(format!("{name}.lumora"))]
        });
        let probes = std::cell::RefCell::new(expected);
        let path = unique_screenshot_path(dir, &stem, &T, |p| {
            let next = probes.borrow_mut().next().unwrap();
            assert_eq!(p.as_os_str(), next.as_os_str());
            p.extension().unwrap() == "lumora" && p != last_doc
        });
        assert!(probes.into_inner().next().is_none());
        assert_eq!(path.as_os_str(), last.as_os_str());
    }

    #[test]
    fn exhausted_screenshot_numbers_return_the_first_png() {
        let path = unique_screenshot_path(Path::new(""), DEFAULT_TEMPLATE, &T, |p| {
            p.extension().unwrap() == crate::lumora_doc::EXTENSION
        });
        assert_eq!(path, Path::new("Lumora 2026-11-15 at 04.30.12.png"));
    }

    #[test]
    fn scan_budget_requires_fresh_numbers_in_each_batch() {
        for batch in 0..4 {
            let start = batch * SCAN_BATCH;
            let threshold = match batch {
                0 => MIN_NEW_SLOTS - DIRECT_PROBES as usize,
                3 => SCAN_BATCH / 2,
                _ => MIN_NEW_SLOTS,
            };
            for hits in [threshold - 1, threshold] {
                let mut entries = vec![None; NUMBER_SLOTS + 1];
                for (i, entry) in entries[..start + hits].iter_mut().enumerate() {
                    *entry = Some(i);
                }
                // Duplicates within this batch and across batches cannot
                // earn another batch. Missing entries also cost a slot.
                entries[start + hits..start + SCAN_BATCH - 1].fill(Some(0));
                let next = start + SCAN_BATCH;
                entries[next] = Some(next);
                let mut iter = entries.into_iter();
                let mut probes = Vec::new();
                let taken = scan_slots(&mut iter, |n| {
                    probes.push(n);
                    true
                });
                let continued = hits == threshold;
                assert_eq!(probes.len(), usize::from(continued));
                if continued {
                    assert_eq!(probes[0], DIRECT_PROBES + 1 + (start + hits) as u32);
                }
                assert_eq!(taken.contains(next), continued);
                let consumed = if continued { next + SCAN_BATCH } else { next };
                assert_eq!(iter.len(), NUMBER_SLOTS + 1 - consumed);
            }
        }
    }

    #[test]
    fn mixed_scan_checks_the_next_number_without_marking_it() {
        // One matching name per eight entries. A document paired with a PNG
        // adds no new number. Stop at the first unoccupied run boundary.
        let slots = (1u32..=128).flat_map(|n| {
            let slot = n.checked_sub(DIRECT_PROBES + 1).map(|i| i as usize);
            [None, slot, slot, None, None, None, None, None]
        });
        for stop in [33, 65, 97, 129] {
            let mut entries = slots.clone();
            let mut probes = Vec::new();
            let taken = scan_slots(&mut entries, |n| {
                probes.push(n);
                n != stop
            });
            assert_eq!(probes, (33..=stop.min(97)).step_by(32).collect::<Vec<_>>());
            // At an early stop we already read one unrelated entry ahead.
            let remaining = (129 - stop) as usize * 8;
            assert_eq!(entries.count(), remaining.saturating_sub(1));
            assert_eq!(taken.count(), (stop - 1 - DIRECT_PROBES) as usize);
            assert!(!taken.contains(taken.count()));
        }
    }

    #[test]
    fn mixed_scan_uses_the_next_entry_and_stops_at_eof_without_probing() {
        // The first item of each new batch is the next exact match.
        for batches in 1..=4 {
            let matches = batches * MIN_NEW_SLOTS;
            let slots = (0..matches).flat_map(|i| [Some(i), None, None, None, None, None, None, None]);
            let taken = scan_slots(slots, |_| unreachable!());
            assert_eq!(taken.count(), matches);
            assert!(taken.contains(matches - 1));
        }
    }

    #[cfg(unix)]
    #[test]
    fn mixed_scan_rechecks_the_pair_when_the_directory_changes() {
        use std::cell::Cell;

        let dir = Path::new("shots");
        let doc = dir.join("shot (33).lumora");
        for initially_taken in [false, true] {
            let scanned = Cell::new(false);
            let path = screenshot_path_with(
                dir,
                "shot",
                &T,
                |p| {
                    if !scanned.get() {
                        return true;
                    }
                    // A document may have appeared or disappeared since
                    // the scan. The missing bit must still trigger a check.
                    p == doc && !initially_taken
                },
                |_| {
                    let slots = (0..24).map(Some).chain(std::iter::repeat(None));
                    Some(scan_slots(slots, |n| {
                        assert_eq!(n, 33);
                        scanned.set(true);
                        initially_taken
                    }))
                },
            );
            assert!(scanned.get());
            let name = if initially_taken { "shot (33).png" } else { "shot (34).png" };
            assert_eq!(path, dir.join(name));
        }
    }

    #[test]
    fn scan_confirms_a_gap_before_stopping_and_leaves_it_for_the_pair_check() {
        for batch in 1..=4 {
            let end = batch * SCAN_BATCH;
            let gap = end - 1;
            // Skip the last number in the batch. Even if a probe reports
            // it occupied, no directory entry has confirmed the type.
            for occupied in [false, true] {
                let mut slots = (0..gap).chain([end, end + 1]).map(Some);
                let mut probes = Vec::new();
                let taken = scan_slots(&mut slots, |n| {
                    probes.push(n);
                    occupied
                });
                assert_eq!(probes, [DIRECT_PROBES + 1 + gap as u32]);
                assert_eq!(slots.count(), usize::from(!occupied));
                assert!(!taken.contains(gap));
                assert!(taken.contains(end));
                assert_eq!(taken.contains(end + 1), occupied);
            }
        }
    }

    #[test]
    fn scan_accepts_out_of_order_entries_only_when_seen() {
        let mut requested = Vec::new();
        let entries = (1..=SCAN_BATCH).chain([0]).map(Some);
        let taken = scan_slots(entries, |n| {
            requested.push(n);
            true
        });
        assert_eq!(requested, [DIRECT_PROBES + 1]);
        assert_eq!(taken.count(), SCAN_BATCH + 1);
        assert!(taken.contains(0));
    }

    #[test]
    fn dense_scan_checks_for_more_conflicts_before_extending() {
        let run = (0..REGULAR_SCAN).map(Some);
        let taken = scan_slots(run.clone(), |_| unreachable!());
        assert_eq!(taken.count(), REGULAR_SCAN);

        let mut unrelated = run.clone().chain([None, Some(REGULAR_SCAN + 1)]);
        let mut probes = Vec::new();
        let taken = scan_slots(&mut unrelated, |n| {
            probes.push(n);
            false
        });
        assert_eq!(probes, [DIRECT_PROBES + 1 + REGULAR_SCAN as u32]);
        assert_eq!(taken.count(), REGULAR_SCAN);
        assert_eq!(unrelated.next(), Some(Some(REGULAR_SCAN + 1)));

        let taken = scan_slots(run.chain([Some(REGULAR_SCAN)]), |_| unreachable!());
        assert!(taken.contains(REGULAR_SCAN));
    }

    #[test]
    fn scan_budget_stops_after_five_dense_batches() {
        let mut entries = (0..NUMBER_SLOTS).map(Some).chain([None]);
        let taken = scan_slots(&mut entries, |_| unreachable!());
        assert_eq!(taken.count(), NUMBER_SLOTS);
        assert_eq!(entries.next(), Some(None));
    }

    #[test]
    fn scan_slots_distinguish_word_boundaries_and_duplicate_pairs() {
        let indices = [0, 62, 63, 64, 127, 128, 255, 256, 511, 512, 767, 768, NUMBER_SLOTS - 1];
        let taken = scan_slots(indices.into_iter().chain(indices).map(Some), |_| unreachable!());
        assert_eq!(taken.count(), indices.len());
        for i in 0..=NUMBER_SLOTS {
            assert_eq!(taken.contains(i), indices.contains(&i), "slot {i}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn sparse_directory_hints_skip_only_known_conflicts() {
        use std::cell::Cell;

        let dir = Path::new("shots");
        let doc = format!("shot ({}).lumora", DIRECT_PROBES + 2);
        let probes = Cell::new(0);
        let path = screenshot_path_with(
            dir,
            "shot",
            &T,
            |p| {
                probes.set(probes.get() + 1);
                probes.get() <= DIRECT_PROBES || p.ends_with(&doc)
            },
            |stem| {
                assert_eq!(stem, "shot");
                assert_eq!(probes.get(), DIRECT_PROBES);
                Some(scan_slots([Some(0), Some(2)].into_iter(), |_| unreachable!()))
            },
        );
        assert_eq!(path, dir.join(format!("shot ({}).png", DIRECT_PROBES + 4)));
        assert_eq!(probes.get(), DIRECT_PROBES + 4);
    }

    #[cfg(unix)]
    #[test]
    fn full_directory_hints_resume_probes_through_exhaustion() {
        use std::cell::Cell;

        let probes = Cell::new(0);
        let path = screenshot_path_with(
            Path::new(""),
            "shot",
            &T,
            |_| {
                probes.set(probes.get() + 1);
                true
            },
            |_| Some(scan_slots((0..NUMBER_SLOTS).map(Some), |_| unreachable!())),
        );
        assert_eq!(path, Path::new("shot.png"));
        assert_eq!(probes.get(), LAST_NUMBER - NUMBER_SLOTS as u32);
    }

    #[cfg(unix)]
    #[test]
    fn disk_scan_respects_gaps_exact_names_and_dangling_links() {
        use std::fs::{self, File};
        use std::os::unix::fs::symlink;

        let dir = std::env::temp_dir().join(format!("lumora-naming-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let stem = "截图.01";
        let file = |suffix: &str| dir.join(format!("{stem}{suffix}"));
        let mut files = vec![file(".png")];
        for n in 2..=17 {
            let ext = if n % 2 == 0 { "png" } else { "lumora" };
            files.push(file(&format!(" ({n}).{ext}")));
        }
        files.extend([" (018).png", " (+18).lumora", " (18).png.bak", "x (18).png", " (19).png"].map(file));
        for path in &files {
            File::create_new(path).unwrap();
        }
        assert!(occupied_numbers(&dir, stem).is_none());
        let hint = file(" (64).lumora");
        File::create_new(&hint).unwrap();
        assert!(occupied_numbers(&dir, stem).is_none());
        let next = file(" (33).lumora");
        File::create_new(&next).unwrap();
        assert!(occupied_numbers(&dir, stem).is_some());
        fs::remove_file(next).unwrap();
        let middle = file(" (32).png");
        File::create_new(&middle).unwrap();
        files.push(middle);
        let boundaries = [264, 265, 520, 521, 1032, 1033, 1288, 1289];
        for number in boundaries {
            let path = file(&format!(" ({number}).lumora"));
            File::create_new(&path).unwrap();
            files.push(path);
        }
        let near = file(" (16).png");
        fs::remove_file(&near).unwrap();
        assert!(occupied_numbers(&dir, stem).is_some());
        assert_eq!(screenshot_path_on_disk(&dir, stem, &T), near);
        File::create_new(&near).unwrap();
        let gap = file(" (18).png");
        symlink("missing", &gap).unwrap();
        let taken = occupied_numbers(&dir, stem).unwrap();
        let first = (17 - DIRECT_PROBES - 1) as usize;
        assert!(taken.contains(first));
        assert!(!taken.contains(first + 1));
        assert!(taken.contains(first + 2));
        for number in boundaries {
            assert_eq!(taken.contains((number - DIRECT_PROBES - 1) as usize), number <= 1288);
        }
        assert_eq!(screenshot_path_on_disk(&dir, stem, &T), gap);
        let doc = file(" (18).lumora");
        File::create_new(&doc).unwrap();
        assert_eq!(screenshot_path_on_disk(&dir, stem, &T), file(" (20).png"));
        for path in files.into_iter().chain([gap, doc, hint]) {
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn screenshot_preserves_non_utf8_directories() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = Path::new(OsStr::from_bytes(b"/shots/\xff"));
        let doc = dir.join("Lumora 2026-11-15 at 04.30.12.lumora");
        let path = unique_screenshot_path(dir, DEFAULT_TEMPLATE, &T, |p| p == doc);
        assert_eq!(path, dir.join("Lumora 2026-11-15 at 04.30.12 (2).png"));
    }
}
