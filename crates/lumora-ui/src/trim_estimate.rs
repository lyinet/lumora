//! The GIF label only changes at frame boundaries or when its presentation changes.

use std::cell::Cell;

use lumora_core::clip::GifEstimate;
use lumora_core::format::{append_file_size, append_u64};
use lumora_core::i18n::{Language, Msg};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct EstimateLabel {
    estimate: GifEstimate,
    size: (u32, u32),
    language: Language,
}

impl EstimateLabel {
    pub(crate) fn new(estimate: GifEstimate, size: (u32, u32), language: Language) -> Self {
        Self { estimate, size, language }
    }

    pub(crate) fn changed_text(self, previous: &Cell<Option<Self>>) -> Option<String> {
        if previous.get() == Some(self) {
            return None;
        }
        // Write all fields, including the optional warning, into one buffer.
        let frames = Field::Frames(self.estimate.frames);
        let mut text = String::with_capacity(96);
        append_fields(
            &mut text,
            Msg::GifEstimate.text(self.language),
            &[Field::Bytes(self.estimate.bytes), frames, Field::Dimensions(self.size)],
        );
        if self.estimate.capped {
            text.push_str(" · ");
            append_fields(&mut text, Msg::GifCapped.text(self.language), &[frames]);
        }
        previous.set(Some(self));
        Some(text)
    }
}

#[derive(Clone, Copy)]
enum Field {
    Bytes(u64),
    Frames(usize),
    Dimensions((u32, u32)),
}

// These two templates only have single-digit fields with numeric labels.
// Append in translation order without rebuilding the string for each field.
fn append_fields(out: &mut String, mut template: &str, fields: &[Field]) {
    while let Some((literal, tail)) = template.split_once('{') {
        out.push_str(literal);
        let field = match tail.as_bytes() {
            [digit @ b'0'..=b'9', b'}', ..] => fields.get(usize::from(digit - b'0')),
            _ => None,
        };
        if let Some(&value) = field {
            match value {
                Field::Bytes(n) => append_file_size(out, n),
                Field::Frames(n) => append_u64(out, n as u64),
                Field::Dimensions((w, h)) => {
                    append_u64(out, u64::from(w));
                    out.push_str(" × ");
                    append_u64(out, u64::from(h));
                }
            }
            template = &tail[2..];
        } else {
            out.push('{');
            template = tail;
        }
    }
    out.push_str(template);
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumora_core::clip::TrimRange;
    use lumora_core::format::{dimensions, file_size};
    use lumora_core::i18n::format_args_into;

    #[test]
    fn only_skip_identical_labels_in_the_same_window() {
        let last = Cell::new(None);
        let label =
            |seconds, size, lang| EstimateLabel::new(GifEstimate::new(TrimRange::full(seconds), 20, size), size, lang);
        let size = (640, 360);
        let full = label(60.0, size, Language::En);
        let first = full.changed_text(&last).unwrap();
        assert_eq!(label(60.01, size, Language::En).changed_text(&last), None);
        assert_eq!(full.changed_text(&Cell::new(None)), Some(first.clone()));

        // The count and byte estimate are identical across the cap.
        let capped = label(60.03, size, Language::En);
        assert_eq!(capped.changed_text(&last), Some(format!("{first} · only the first 1200 frames")));
        assert_eq!(capped.changed_text(&last), None);
        assert_eq!(full.changed_text(&last), Some(first));
        // Same pixel count, different dimensions.
        assert!(label(60.0, (360, 640), Language::En).changed_text(&last).unwrap().contains("360 × 640"));
        assert!(label(1.0, (360, 640), Language::En).changed_text(&last).unwrap().contains("20 frames"));
    }

    #[test]
    fn language_changes_match_the_standard_formatter_with_and_without_a_cap() {
        let last = Cell::new(None);
        for (seconds, fps, size) in [
            (0.0, 15, (1, 1)),
            (1.0, 15, (640, 360)),
            (999.0, 1, (999, 1_000)),
            (1_000.0, 1, (9_999, 10_000)),
            (80.0, 15, (640, 360)),
            (100.0, 15, (640, 360)),
            (100.0, 15, (u32::MAX, u32::MAX)),
        ] {
            let e = GifEstimate::new(TrimRange::full(seconds), fps, size);
            for language in Language::ALL {
                let label = EstimateLabel::new(e, size, language);
                let mut expected = format_args_into(
                    Msg::GifEstimate.text(language),
                    &[&file_size(e.bytes), &e.frames, &dimensions(size.0, size.1)],
                );
                if e.capped {
                    expected =
                        format!("{expected} · {}", format_args_into(Msg::GifCapped.text(language), &[&e.frames]));
                }
                assert_eq!(label.changed_text(&last), Some(expected));
                assert_eq!(label.changed_text(&last), None);
            }
        }
    }

    #[test]
    fn fields_can_repeat_or_move_and_unknown_braces_stay_literal() {
        let mut text = String::new();
        append_fields(
            &mut text,
            "{2} · {1} · {0} {1} {3} {x} {",
            &[Field::Bytes(1_250), Field::Frames(2), Field::Dimensions((640, 360))],
        );
        assert_eq!(text, "640 × 360 · 2 · 1.2 KB 2 {3} {x} {");
    }
}
