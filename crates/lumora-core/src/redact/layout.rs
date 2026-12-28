//! Mapping text matches back onto the image.
//!
//! OCR gives one box per recognised run. [`ocr_lines`] groups runs into
//! reading-order lines exactly like [`crate::ocr::assemble`] and remembers
//! which chars of the joined line came from which box. A match's char range
//! is then cut out of each box it touches, proportionally by estimated
//! glyph width (CJK and full-width glyphs are about twice as wide as Latin
//! ones), and padded a little so anti-aliased edges are covered too.

use std::ops::Range;

use super::{Finding, Hit, TEXT_PAD};
use crate::geometry::Rect;
use crate::ocr::{is_cjk, joiner, lines, TextBox};

/// One OCR box inside a line: which chars of the line it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    /// Char range in [`OcrLine::text`].
    pub chars: Range<usize>,
    pub rect: Rect,
}

/// A line of OCR text in reading order.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrLine {
    pub text: String,
    /// Union of the segments' boxes.
    pub rect: Rect,
    pub segments: Vec<Segment>,
}

/// Group OCR boxes into lines (reading order), keeping char ↔ box mapping.
pub fn ocr_lines(boxes: &[TextBox]) -> Vec<OcrLine> {
    lines(boxes)
        .into_iter()
        .map(|line| {
            let mut text = String::with_capacity(line.boxes.iter().map(|b| b.text.len() + 1).sum());
            let mut segments = Vec::with_capacity(line.boxes.len());
            join_runs(&line.boxes, &mut text, &mut segments);
            OcrLine { text, rect: line.rect, segments }
        })
        .collect()
}

pub(super) fn join_runs(boxes: &[&TextBox], text: &mut String, segments: &mut Vec<Segment>) {
    text.clear();
    segments.clear();
    let mut count = 0usize;
    for b in boxes {
        let t = b.text.trim();
        if !text.is_empty() {
            let j = joiner(text, t);
            text.push_str(j);
            count += j.chars().count();
        }
        let n = t.chars().count();
        segments.push(Segment { chars: count..count + n, rect: b.rect });
        text.push_str(t);
        count += n;
    }
}

// Dense lines measure the same glyphs for both total and partial widths.
const ASCII_WEIGHTS: [f64; 128] = {
    let mut weights = [0.55; 128];
    let mut i = 0;
    while i < weights.len() {
        weights[i] = match i as u8 as char {
            ' ' => 0.3,
            'i' | 'l' | 'j' | 'I' | '.' | ',' | ':' | ';' | '|' | '\'' | '!' | '1' | 'f' | 't' | 'r' => 0.35,
            'A'..='Z' | 'm' | 'w' | '@' | '%' => 0.7,
            '0'..='9' => 0.58,
            _ => 0.55,
        };
        i += 1;
    }
    weights
};

/// Relative advance width of `c` (Latin lowercase ≈ 0.55 em).
pub fn char_weight(c: char) -> f64 {
    if c.is_ascii() {
        ASCII_WEIGHTS[c as usize]
    } else if is_cjk(c) {
        1.0
    } else {
        0.55
    }
}

/// The part of `rect` (a box holding `text`) covering chars `range`.
pub fn sub_rect(text: &str, rect: Rect, range: Range<usize>) -> Rect {
    weighted_rect(text.chars(), rect, range)
}

fn weighted_rect(chars: impl Iterator<Item = char>, rect: Rect, range: Range<usize>) -> Rect {
    // Match f64::sum on empty slices, including the sign of zero.
    let (mut total, mut before, mut inside) = (-0.0, -0.0, -0.0);
    let start = range.start.min(range.end);
    // Accumulate each sum in glyph order, including for partial matches.
    // Subtracting two prefix sums can round differently at mask edges.
    for (i, weight) in chars.map(char_weight).enumerate() {
        total += weight;
        if i < start {
            before += weight;
        } else if i < range.end {
            inside += weight;
        }
    }
    measured_rect(rect, total, before, inside)
}

fn measured_rect(rect: Rect, total: f64, before: f64, inside: f64) -> Rect {
    if total <= 0.0 {
        return rect;
    }
    let x = rect.min_x() + rect.width() * before / total;
    Rect::new(x, rect.min_y(), rect.width() * inside / total, rect.height())
}

/// Rects covering chars `range` of `line` (one per box it touches, so a
/// match spanning two runs leaves the gap between them alone), each grown
/// by `pad` × the box height.
pub fn hit_rects(line: &OcrLine, range: Range<usize>, pad: f64) -> Vec<Rect> {
    let chars: Vec<char> = line.text.chars().collect();
    segment_rects(&line.segments, &chars, range, pad)
}

/// Hits arrive sorted and disjoint. Measure each glyph once when several
/// hits share a box. Save (prefix, interior) widths until we know the total.
/// Adding each interior from scratch keeps scalar rounding at mask edges.
pub(super) fn append_findings(
    out: &mut Vec<Finding>,
    widths: &mut Vec<(f64, f64)>,
    segments: &[Segment],
    chars: &[char],
    hits: &[Hit],
) {
    if let [seg] = segments {
        if hits.len() > 1 && seg.chars == (0..chars.len()) {
            widths.clear();
            widths.reserve(hits.len());
            let mut prefix = -0.0;
            let mut pos = 0;
            let pad = seg.rect.height() * TEXT_PAD;
            out.reserve(hits.len());
            for hit in hits {
                for &c in &chars[pos..hit.range.start] {
                    prefix += char_weight(c);
                }
                let before = prefix;
                let mut inside = -0.0;
                for &c in &chars[hit.range.clone()] {
                    let weight = char_weight(c);
                    prefix += weight;
                    inside += weight;
                }
                pos = hit.range.end;
                widths.push((before, inside));
            }
            for &c in &chars[pos..] {
                prefix += char_weight(c);
            }
            let total = prefix;
            for (hit, &(before, inside)) in hits.iter().zip(widths.iter()) {
                let r = measured_rect(seg.rect, total, before, inside);
                out.push(Finding { category: hit.category, rects: vec![r.inset(-pad, -pad * 0.8)] });
            }
            return;
        }
    }
    for hit in hits {
        let rects = segment_rects(segments, chars, hit.range.clone(), TEXT_PAD);
        if !rects.is_empty() {
            out.push(Finding { category: hit.category, rects });
        }
    }
}

fn segment_rects(segments: &[Segment], chars: &[char], range: Range<usize>, pad: f64) -> Vec<Rect> {
    // Most matches touch a single box. Grow only for split matches.
    let mut rects = Vec::with_capacity(1);
    for seg in segments {
        let s = range.start.max(seg.chars.start);
        let e = range.end.min(seg.chars.end);
        if s >= e {
            continue;
        }
        let text = chars[seg.chars.clone()].iter().copied();
        let r = if s == seg.chars.start && e == seg.chars.end {
            // Keep the same floating-point rounding as a partial hit.
            let total = text.map(char_weight).sum();
            measured_rect(seg.rect, total, -0.0, total)
        } else {
            weighted_rect(text, seg.rect, s - seg.chars.start..e - seg.chars.start)
        };
        let p = seg.rect.height() * pad;
        rects.push(r.inset(-p, -p * 0.8));
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tb(t: &str, x: f64, y: f64, w: f64) -> TextBox {
        TextBox::new(t, Rect::new(x, y, w, 20.0))
    }

    #[test]
    fn lines_track_char_ranges_per_box() {
        let lines =
            ocr_lines(&[tb("mail:", 0.0, 0.0, 50.0), tb("a@b.co", 60.0, 0.0, 60.0), tb("你好", 0.0, 40.0, 40.0)]);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "mail: a@b.co");
        assert_eq!(lines[0].segments[1].chars, 6..12);
        assert_eq!(lines[1].segments[0].chars, 0..2);
    }

    #[test]
    fn sub_rects_are_proportional_and_cjk_aware() {
        let r = Rect::new(0.0, 0.0, 100.0, 20.0);
        // Uniform glyphs: the second half of "aaaa" is the right half.
        let half = sub_rect("aaaa", r, 2..4);
        assert!((half.min_x() - 50.0).abs() < 1e-9 && (half.width() - 50.0).abs() < 1e-9);
        // "ab中文": the two CJK chars take more than half the width.
        let cjk = sub_rect("ab中文", r, 2..4);
        assert!(cjk.width() > 60.0 && (cjk.max_x() - 100.0).abs() < 1e-9);
        assert_eq!(sub_rect("", r, 0..0), r);
    }

    #[test]
    fn glyph_sums_match_clamped_slices_for_mixed_widths() {
        let text = "a中i1，擷取 👋";
        let weights: Vec<_> = text.chars().map(char_weight).collect();
        let total: f64 = weights.iter().sum();
        let r = Rect::new(-0.0, 0.5, 115.75, 20.0);
        for start in 0..=weights.len() + 1 {
            for end in 0..=weights.len() + 1 {
                let e = end.min(weights.len());
                let s = start.min(e);
                let x = r.min_x() + r.width() * weights[..s].iter().sum::<f64>() / total;
                let w = r.width() * weights[s..e].iter().sum::<f64>() / total;
                let part = sub_rect(text, r, start..end);
                assert_eq!(part.min_x().to_bits(), x.to_bits());
                assert_eq!(part.width().to_bits(), w.to_bits());
            }
        }
    }

    #[test]
    fn whole_segment_keeps_scalar_rounding_and_padding() {
        for width in [0.1, 31.7, 129.0, 510.25] {
            let line = ocr_lines(&[tb("前", 0.0, 0.0, 10.0), tb("Wi文", 20.0, 0.0, width)]).remove(0);
            let seg = &line.segments[1];
            let expected = sub_rect("Wi文", seg.rect, 0..3).inset(-2.0, -1.6);
            let pad = 2.0 / seg.rect.height();
            assert_eq!(hit_rects(&line, seg.chars.clone(), pad), [expected]);
        }
    }

    #[test]
    fn hit_rects_split_across_boxes_and_pad() {
        let lines = ocr_lines(&[tb("call 138", 0.0, 0.0, 80.0), tb("0013 8000", 100.0, 0.0, 90.0)]);
        let line = &lines[0];
        assert_eq!(line.text, "call 138 0013 8000");
        let rects = hit_rects(line, 5..18, 0.1);
        assert_eq!(rects.len(), 2);
        assert!(rects[0].min_x() > 30.0 && rects[0].max_x() >= 80.0);
        assert!(rects[1].min_x() < 100.0 && rects[1].max_x() > 190.0);
        assert!(rects[0].min_y() < 0.0 && rects[0].max_y() > 20.0);
    }
}
