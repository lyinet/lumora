//! Small text formatters shared by HUDs.

use std::fmt::Write;

/// Unix seconds as a UTC date and time with an explicit zone.
pub fn format_utc(secs: u64) -> String {
    let (y, m, d) = civil_from_days((secs / 86_400) as i64);
    let rem = secs % 86_400;
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Gregorian date for a signed number of civil days since 1970-01-01.
pub(crate) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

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

/// Append an unsigned integer in decimal. Most HUD values (frame count,
/// dimensions and the whole part of a scaled file size) fit in four digits.
// Inline both appenders into the localized GIF templates so known literals
// and small values can share the caller's buffer capacity checks.
#[inline(always)]
pub fn append_u64(out: &mut String, n: u64) {
    if n >= 10_000 {
        return append_large_integer(out, n);
    }
    // Each ASCII pair is zero-padded, so 1005 can be written as "10" and "05".
    const PAIRS: &str = concat!(
        "0001020304050607080910111213141516171819",
        "2021222324252627282930313233343536373839",
        "4041424344454647484950515253545556575859",
        "6061626364656667686970717273747576777879",
        "8081828384858687888990919293949596979899",
    );
    let pair = |two: usize| &PAIRS[2 * two..2 * two + 2];
    let n = n as usize;
    if n >= 1_000 {
        out.push_str(pair(n / 100));
    } else if n >= 100 {
        out.push(char::from(b'0' + (n / 100) as u8));
    } else if n < 10 {
        out.push(char::from(b'0' + n as u8));
        return;
    }
    out.push_str(pair(n % 100));
}

// Keep the general formatters out of each inlined copy.
#[cold]
fn append_large_integer(out: &mut String, n: u64) {
    write!(out, "{n}").unwrap();
}

/// Append the same size as [`file_size`] without allocating a temporary label.
#[inline(always)]
pub fn append_file_size(out: &mut String, bytes: u64) {
    if bytes < 1000 {
        append_u64(out, bytes);
        out.push_str(" B");
        return;
    }
    let (tenths, unit) = if bytes < 1_000_000 {
        (rounded_tenths(bytes, 100), "KB")
    } else if bytes < 1_000_000_000 {
        (rounded_tenths(bytes, 100_000), "MB")
    } else if bytes < 1_000_000_000_000 {
        (rounded_tenths(bytes, 100_000_000), "GB")
    } else {
        // TB values can lose whole bytes during conversion. Keep the same
        // floating-point scaling as file_size, even for u64::MAX.
        let (v, unit) = scaled_size(bytes);
        let scaled = v * 10.0;
        let tenths = (scaled + 0.5) as u32;
        ((scaled != f64::from(tenths) - 0.5).then_some(tenths), unit)
    };
    if let Some(tenths) = tenths {
        append_u64(out, u64::from(tenths / 10));
        out.push('.');
        out.push(char::from(b'0' + (tenths % 10) as u8));
        out.push(' ');
        out.push_str(unit);
    } else {
        append_size_at_tie(out, bytes);
    }
}

#[cold]
fn append_size_at_tie(out: &mut String, bytes: u64) {
    let (v, unit) = scaled_size(bytes);
    write!(out, "{v:.1} {unit}").unwrap();
}

// Below 1 TB the error from scaling by 1000 up to three times is less
// than one byte. Only exact half steps can round differently in file_size.
#[inline]
fn rounded_tenths(bytes: u64, bytes_per_tenth: u64) -> Option<u32> {
    let adjusted = bytes + bytes_per_tenth / 2;
    (adjusted % bytes_per_tenth != 0).then_some((adjusted / bytes_per_tenth) as u32)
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
    fn appended_integers_match_display_across_the_fast_path_and_fallback() {
        let mut text = String::from("≈ ");
        for n in (0..=10_000).chain([10_001, 12_345, u64::from(u32::MAX), u64::MAX]) {
            text.truncate("≈ ".len());
            append_u64(&mut text, n);
            assert_eq!(text, format!("≈ {n}"));
        }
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
            // Check both unit boundaries and every half step from 1.05
            // through 999.95, including values that display as 1000.0.
            for twentieths in (21..20_000).step_by(2).chain([20, 20_000]) {
                let boundary = unit / 20 * twentieths;
                for bytes in [boundary - 1, boundary, boundary + 1] {
                    check(bytes);
                }
            }
        }
    }
}
