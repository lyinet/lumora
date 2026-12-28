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
//! the system calendar in the user's time zone), keeping this module pure.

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

/// The default name has fixed separators and seven pairs of decimal digits.
/// Keep the usual formatting rules for wider fields and signed years.
fn push_default_stem(out: &mut String, t: &DateTimeParts) {
    use std::fmt::Write;

    fn push_pair(out: &mut String, n: u32) {
        out.push(char::from(b'0' + (n / 10) as u8));
        out.push(char::from(b'0' + (n % 10) as u8));
    }

    if !(0..=9999).contains(&t.year) || [t.month, t.day, t.hour, t.minute, t.second].iter().any(|&n| n > 99) {
        write!(
            out,
            "Lumora {:04}-{:02}-{:02} at {:02}.{:02}.{:02}",
            t.year, t.month, t.day, t.hour, t.minute, t.second
        )
        .expect("writing to a String");
        return;
    }
    let year = t.year as u32;
    out.push_str("Lumora ");
    push_pair(out, year / 100);
    push_pair(out, year % 100);
    out.push('-');
    push_pair(out, t.month);
    out.push('-');
    push_pair(out, t.day);
    out.push_str(" at ");
    push_pair(out, t.hour);
    out.push('.');
    push_pair(out, t.minute);
    out.push('.');
    push_pair(out, t.second);
}

/// Expand `template` into a file stem (no extension). The result is
/// sanitised for Finder: `/` and `:` become `-`, control characters are
/// dropped, and leading dots are removed so files are never hidden.
pub fn render(template: &str, t: &DateTimeParts, kind: CaptureKind) -> String {
    if template == DEFAULT_TEMPLATE {
        let mut stem = String::with_capacity(DEFAULT_STEM_LEN);
        push_default_stem(&mut stem, t);
        return stem;
    }
    let date = format!("{:04}-{:02}-{:02}", t.year, t.month, t.day);
    let time = format!("{:02}.{:02}.{:02}", t.hour, t.minute, t.second);
    let out = template
        .replace("{date}", &date)
        .replace("{time}", &time)
        .replace("{YYYY}", &format!("{:04}", t.year))
        .replace("{MM}", &format!("{:02}", t.month))
        .replace("{DD}", &format!("{:02}", t.day))
        .replace("{hh}", &format!("{:02}", t.hour))
        .replace("{mm}", &format!("{:02}", t.minute))
        .replace("{ss}", &format!("{:02}", t.second))
        .replace("{kind}", kind.word());
    let cleaned: String =
        out.chars().filter(|c| !c.is_control()).map(|c| if c == '/' || c == ':' { '-' } else { c }).collect();
    let cleaned = cleaned.trim().trim_start_matches('.').trim().to_string();
    // Finder limits names to 255 bytes; leave room for " (999).png".
    let mut s = cleaned;
    while s.len() > 240 {
        s.pop();
    }
    if s.is_empty() {
        render(DEFAULT_TEMPLATE, t, kind)
    } else {
        s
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
    numbered_path(dir, stem, ext, exists).unwrap_or(first)
}

fn numbered_path(dir: &Path, stem: &str, ext: &str, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    (2..10_000).map(|n| dir.join(format!("{stem} ({n}).{ext}"))).find(|p| !exists(p))
}

/// Check both the screenshot and its matching document for name conflicts.
/// Like [`unique_path`], return the original candidate if all numbers are taken.
pub fn unique_screenshot_path(
    dir: &Path,
    template: &str,
    t: &DateTimeParts,
    exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    use crate::lumora_doc::{pair_taken, EXTENSION};

    let png = CaptureKind::Screenshot.extension();
    let taken = |p: &Path| pair_taken(p, &exists);
    let general = || {
        let stem = render(template, t, CaptureKind::Screenshot);
        unique_path(dir, &stem, png, taken)
    };
    if template != DEFAULT_TEMPLATE {
        return general();
    }

    // Pushing an empty component adds a separator only where needed.
    // Reuse its storage for the default stem, both probes and the result.
    let mut prefix = PathBuf::with_capacity(dir.as_os_str().len() + DEFAULT_STEM_LEN + EXTENSION.len() + 2);
    prefix.push(dir);
    prefix.push("");
    let Ok(mut file) = prefix.into_os_string().into_string() else {
        return general(); // Preserve non-UTF-8 directory names verbatim.
    };
    let stem_start = file.len();
    push_default_stem(&mut file, t);
    let stem_end = file.len();
    file.push('.');
    let ext_start = file.len();
    let mut probe = |ext: &str| {
        file.truncate(ext_start);
        file.push_str(ext);
        exists(Path::new(&file))
    };
    if probe(png) || probe(EXTENSION) {
        if let Some(path) = numbered_path(dir, &file[stem_start..stem_end], png, taken) {
            return path;
        }
    }
    file.truncate(ext_start);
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
    fn exhausted_screenshot_numbers_return_the_first_png() {
        let path = unique_screenshot_path(Path::new(""), DEFAULT_TEMPLATE, &T, |p| {
            p.extension().unwrap() == crate::lumora_doc::EXTENSION
        });
        assert_eq!(path, Path::new("Lumora 2026-11-15 at 04.30.12.png"));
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
