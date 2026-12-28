//! Small text formatters shared by HUDs.

use std::fmt::Write;

/// `m:ss` below an hour, `h:mm:ss` above. Negative input clamps to zero.
pub fn elapsed(seconds: f64) -> String {
    let total = if seconds.is_finite() { seconds.max(0.0).floor() as u64 } else { 0 };
    let (h, m, s) = (total / 3600, (total / 60) % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The selection size pill: `1280 × 720` (pixel dimensions).
pub fn dimensions(width: u32, height: u32) -> String {
    format!("{width} × {height}")
}

/// Human file size: `512 B`, `1.2 MB`.
pub fn file_size(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let (v, unit) = scaled_size(bytes);
    format!("{v:.1} {unit}")
}

/// Append the same size as [`file_size`] without allocating a temporary label.
pub fn append_file_size(out: &mut String, bytes: u64) {
    if bytes < 1000 {
        write!(out, "{bytes} B").unwrap();
        return;
    }
    let (v, unit) = scaled_size(bytes);
    // Even u64::MAX fits in u32 tenths of a TB. Multiplication can hide
    // which side of a tie v was on, so let the formatter resolve those cases.
    let scaled = v * 10.0;
    let tenths = (scaled + 0.5) as u32;
    if scaled == f64::from(tenths) - 0.5 {
        write!(out, "{v:.1} {unit}").unwrap();
    } else {
        write!(out, "{}.", tenths / 10).unwrap();
        out.push(char::from(b'0' + (tenths % 10) as u8));
        out.push(' ');
        out.push_str(unit);
    }
}

fn scaled_size(bytes: u64) -> (f64, &'static str) {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut unit = "B";
    for u in UNITS {
        if v < 1000.0 {
            break;
        }
        v /= 1000.0;
        unit = u;
    }
    (v, unit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_formats() {
        assert_eq!(elapsed(0.0), "0:00");
        assert_eq!(elapsed(7.9), "0:07");
        assert_eq!(elapsed(62.0), "1:02");
        assert_eq!(elapsed(3723.0), "1:02:03");
        assert_eq!(elapsed(-5.0), "0:00");
        assert_eq!(elapsed(f64::NAN), "0:00");
    }

    #[test]
    fn dims_and_sizes() {
        assert_eq!(dimensions(1280, 720), "1280 × 720");
        assert_eq!(file_size(999), "999 B");
        assert_eq!(file_size(1_234_567), "1.2 MB");
        assert_eq!(file_size(5_000_000_000), "5.0 GB");
    }

    #[test]
    fn size_labels_keep_the_original_decimal_and_unit() {
        // Pin the public output independently of the scaling shared by both paths.
        for (bytes, expected) in [
            (0, "0 B"),
            (1_000, "1.0 KB"),
            (1_050, "1.1 KB"),
            (1_150, "1.1 KB"),
            (1_250, "1.2 KB"),
            (1_750, "1.8 KB"),
            (999_999, "1000.0 KB"),
            (1_000_000, "1.0 MB"),
            (u64::MAX, "18446744.1 TB"),
        ] {
            let mut text = String::new();
            append_file_size(&mut text, bytes);
            assert_eq!(text, expected);
            assert_eq!(file_size(bytes), expected);
        }
    }

    #[test]
    fn appended_sizes_match_standard_rounding_at_unit_changes_and_ties() {
        let mut text = String::from("≈ ");
        let mut check = |bytes| {
            text.truncate("≈ ".len());
            append_file_size(&mut text, bytes);
            assert_eq!(text, format!("≈ {}", file_size(bytes)), "bytes={bytes}");
        };
        for bytes in [0, 1, 999, u64::MAX - 1, u64::MAX] {
            check(bytes);
        }
        for unit in [1_000, 1_000_000, 1_000_000_000, 1_000_000_000_000] {
            // Include both directions of ties-to-even, binary approximations
            // just above/below a tie, and rounding up to 1000.0 in the old unit.
            for twentieths in [20, 21, 23, 25, 35, 199, 1_999, 19_999, 20_000] {
                let boundary = unit / 20 * twentieths;
                for bytes in [boundary - 1, boundary, boundary + 1] {
                    check(bytes);
                }
            }
        }
    }
}
