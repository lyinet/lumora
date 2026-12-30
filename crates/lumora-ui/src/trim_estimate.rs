//! The GIF label only changes at frame boundaries or when its presentation changes.

use lumora_core::clip::{GifEstimate, GifFrameCount, TrimRange};
use lumora_core::format::{append_file_size, append_u64, dimensions, file_size};
use lumora_core::i18n::{format_args_into, Language, Msg};

// Field order affects derived equality on the drag path. Keep the presentation
// fields together before the frame count and cap flag (see the BB12 benchmark).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct EstimateLabel {
    size: (u32, u32),
    language: Language,
    count: GifFrameCount,
}

/// Each trim window keeps the last label key and one reusable UTF-8 buffer.
#[derive(Default)]
pub(crate) struct EstimateCache {
    last: Option<EstimateLabel>,
    buffer: String,
}

impl EstimateLabel {
    pub(crate) fn new(range: TrimRange, fps: u32, size: (u32, u32), language: Language) -> Self {
        Self { size, language, count: GifFrameCount::new(range, fps) }
    }

    // Keep the cache hit in the caller, even with three localized render paths.
    #[inline(always)]
    pub(crate) fn changed_text(self, cache: &mut EstimateCache) -> Option<&str> {
        if cache.last == Some(self) {
            return None;
        }
        // Bytes depend only on the frame count and dimensions, both in the key.
        let estimate = self.count.estimate(self.size);
        let text = &mut cache.buffer;
        // Keep render inside each arm so the compiler knows the literal lengths
        // and can discard the fallback for ordered translations.
        match self.language {
            Language::En => const { Templates::localized(Language::En) }.render(estimate, self.size, text),
            Language::ZhHans => const { Templates::localized(Language::ZhHans) }.render(estimate, self.size, text),
            Language::ZhHant => const { Templates::localized(Language::ZhHant) }.render(estimate, self.size, text),
        }
        cache.last = Some(self);
        Some(text)
    }
}

// N literals surround N - 1 ordered fields. Keep the original translation
// for the general formatter when fields are missing, repeated or reordered.
type Template<const N: usize> = Result<[&'static str; N], &'static str>;

struct Templates {
    estimate: Template<4>,
    capped: Template<2>,
}

impl Templates {
    const fn new(estimate: &'static str, capped: &'static str) -> Self {
        Self { estimate: split_ordered(estimate), capped: split_ordered(capped) }
    }

    const fn localized(lang: Language) -> Self {
        Self::new(Msg::GifEstimate.text(lang), Msg::GifCapped.text(lang))
    }

    #[inline(always)]
    fn render(&self, estimate: GifEstimate, (w, h): (u32, u32), text: &mut String) {
        let GifEstimate { bytes, frames, capped } = estimate;
        match self.estimate {
            Ok([prefix, before_frames, before_dimensions, suffix]) => {
                text.clear();
                text.reserve(96);
                text.push_str(prefix);
                append_file_size(text, bytes);
                text.push_str(before_frames);
                append_u64(text, frames as u64);
                text.push_str(before_dimensions);
                append_u64(text, u64::from(w));
                text.push_str(" × ");
                append_u64(text, u64::from(h));
                text.push_str(suffix);
            }
            Err(template) => *text = format_args_into(template, &[&file_size(bytes), &frames, &dimensions(w, h)]),
        }
        if capped {
            text.push_str(" · ");
            match self.capped {
                Ok([prefix, suffix]) => {
                    text.push_str(prefix);
                    append_u64(text, frames as u64);
                    text.push_str(suffix);
                }
                Err(template) => text.push_str(&format_args_into(template, &[&frames])),
            }
        }
    }
}

// Split once at compile time so dragging only writes the literals and values.
const fn split_ordered<const N: usize>(template: &'static str) -> Template<N> {
    let mut parts = [""; N];
    let mut rest = template.as_bytes();
    let (mut i, mut n) = (0, 0);
    while i + 2 < rest.len() {
        if rest[i] == b'{' && rest[i + 2] == b'}' {
            if n + 1 >= N || rest[i + 1] != b'0' + n as u8 {
                return Err(template);
            }
            parts[n] = literal(rest.split_at(i).0);
            n += 1;
            rest = rest.split_at(i + 3).1;
            i = 0;
        } else {
            i += 1;
        }
    }
    if n + 1 != N {
        return Err(template);
    }
    parts[n] = literal(rest);
    Ok(parts)
}

// Both cuts are at ASCII braces, hence also at UTF-8 boundaries.
const fn literal(bytes: &'static [u8]) -> &'static str {
    match std::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(_) => panic!("field splits a UTF-8 character"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumora_core::clip::MAX_GIF_FRAMES;

    #[test]
    fn only_skip_identical_labels_in_the_same_window() {
        let mut last = EstimateCache::default();
        let label = |seconds, size, lang| EstimateLabel::new(TrimRange::full(seconds), 20, size, lang);
        let size = (640, 360);
        let full = label(60.0, size, Language::En);
        let first = full.changed_text(&mut last).unwrap().to_owned();
        assert_eq!(label(60.01, size, Language::En).changed_text(&mut last), None);
        assert_eq!(full.changed_text(&mut EstimateCache::default()), Some(first.as_str()));

        // The count and byte estimate are identical across the cap.
        let capped = label(60.03, size, Language::En);
        assert_eq!(capped.changed_text(&mut last), Some(format!("{first} · only the first 1200 frames").as_str()));
        assert_eq!(capped.changed_text(&mut last), None);
        assert_eq!(full.changed_text(&mut last), Some(first.as_str()));
        // Same pixel count, different dimensions.
        assert!(label(60.0, (360, 640), Language::En).changed_text(&mut last).unwrap().contains("360 × 640"));
        assert!(label(1.0, (360, 640), Language::En).changed_text(&mut last).unwrap().contains("20 frames"));
    }

    #[test]
    fn a_window_reuses_its_buffer_when_a_shorter_label_replaces_a_cap_notice() {
        let size = (640, 360);
        let label = |seconds, language| EstimateLabel::new(TrimRange::full(seconds), 15, size, language);
        let mut cache = EstimateCache::default();
        let capped = label(90.0, Language::En);
        let buffer = capped.changed_text(&mut cache).unwrap().as_ptr();
        assert_eq!(capped.changed_text(&mut cache), None);
        for language in Language::ALL {
            let short = label(1.0, language);
            let text = short.changed_text(&mut cache).unwrap();
            assert_eq!(text.as_ptr(), buffer);
            assert_eq!(Some(text), short.changed_text(&mut EstimateCache::default()));
            assert_eq!(label(90.0, language).changed_text(&mut cache).unwrap().as_ptr(), buffer);
        }
    }

    #[test]
    fn changing_one_label_field_at_a_time_invalidates_the_cache() {
        let mut last = EstimateCache::default();
        let limit = MAX_GIF_FRAMES as f64;
        let size = (640, 360);
        for language in Language::ALL {
            let mut update = |seconds, size| {
                EstimateLabel::new(TrimRange::full(seconds), 1, size, language)
                    .changed_text(&mut last)
                    .map(str::to_owned)
            };
            // Each iteration ends on this same size and count, so only the language changes.
            let full = update(limit, size).unwrap();
            assert_eq!(update(limit + 0.25, size), None);
            assert!(update(limit, (360, 360)).is_some());
            assert!(update(limit, (360, 640)).is_some());
            assert!(update(limit, size).is_some());

            // Crossing the cap keeps both bytes and displayed frame count unchanged.
            assert!(update(limit + 0.5, size).is_some());
            assert_eq!(update(limit + 1.0, size), None);
            assert!(update(limit, size).is_some());
            assert!(update(limit - 1.0, size).is_some());
            assert_eq!(update(limit, size), Some(full));
        }
    }

    #[test]
    fn different_ranges_and_rates_can_share_a_label() {
        for lang in Language::ALL {
            let mut last = EstimateCache::default();
            let mut update = |start, end, fps| {
                EstimateLabel::new(TrimRange { start, end }, fps, (854, 480), lang).changed_text(&mut last).map(|_| ())
            };
            assert!(update(0.0, 1.0, 20).is_some());
            assert_eq!(update(3.0, 5.0, 10), None);
            assert_eq!(update(0.0, 0.4, u32::MAX), None);
            assert!(update(0.0, 0.41, 50).is_some());
            assert!(update(0.0, 1200.0, 0).is_some());
            assert!(update(0.0, 1200.5, 1).is_some());
            assert_eq!(update(0.0, f64::INFINITY, 1), None);
            assert!(update(0.0, f64::NAN, 1).is_some());
            assert_eq!(update(1.0, 0.0, 50), None);
        }
    }

    #[test]
    fn language_changes_and_frame_updates_match_the_standard_formatter_through_the_cap() {
        let mut last = EstimateCache::default();
        let mut check = |seconds, fps, size, language| {
            let e = GifEstimate::new(TrimRange::full(seconds), fps, size);
            let label = EstimateLabel::new(TrimRange::full(seconds), fps, size, language);
            let mut expected = format_args_into(
                Msg::GifEstimate.text(language),
                &[&file_size(e.bytes), &e.frames, &dimensions(size.0, size.1)],
            );
            if e.capped {
                expected = format!("{expected} · {}", format_args_into(Msg::GifCapped.text(language), &[&e.frames]));
            }
            assert_eq!(label.changed_text(&mut last), Some(expected.as_str()), "{language:?} {e:?}");
            assert_eq!(label.changed_text(&mut last), None);
        };
        for (seconds, fps, size) in [
            (0.0, 15, (1, 1)),
            (1.0, 15, (640, 360)),
            // 322,950 bytes hits a rounding tie and the width needs five digits.
            (1.0, 1, (16_384, 56)),
            (999.0, 1, (999, 1_000)),
            (1_000.0, 1, (9_999, 10_000)),
            (80.0, 15, (640, 360)),
            (100.0, 15, (640, 360)),
            (100.0, 15, (u32::MAX, u32::MAX)),
        ] {
            for language in Language::ALL {
                check(seconds, fps, size, language);
            }
        }
        for language in Language::ALL {
            for frames in 1..=MAX_GIF_FRAMES + 1 {
                check(frames as f64, 1, (640, 360), language);
            }
        }
    }

    #[test]
    fn shipped_templates_use_ordered_fields() {
        for language in Language::ALL {
            let templates = Templates::localized(language);
            assert!(templates.estimate.is_ok(), "{language:?}");
            assert!(templates.capped.is_ok(), "{language:?}");
        }
    }

    #[test]
    fn adjacent_fields_and_multibyte_literals_split_at_character_boundaries() {
        assert_eq!(split_ordered("約{0}{1}畫格{2}"), Ok(["約", "", "畫格", ""]));
        assert_eq!(split_ordered::<4>("{0} {2}"), Err("{0} {2}"));
        assert_eq!(split_ordered::<2>("{0}{0}"), Err("{0}{0}"));
    }

    #[test]
    fn fields_can_repeat_or_move_and_unknown_braces_stay_literal() {
        let estimate = GifEstimate { frames: 2, capped: true, bytes: 1_250 };
        let template = Templates::new("{2} · {1} · {0} {1} {3} {x} {", "{0}/{0}");
        let mut text = String::from("previous");
        template.render(estimate, (640, 360), &mut text);
        assert_eq!(text, "640 × 360 · 2 · 1.2 KB 2 {3} {x} { · 2/2");
    }
}
