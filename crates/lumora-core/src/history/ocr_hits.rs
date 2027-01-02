//! Navigate matches in one screenshot without changing its OCR or annotations.
use super::{ocr_excerpt, HistoryItem};
use crate::geometry::Rect;
use crate::ocr::{assemble, TextBox};
use crate::redact::layout::{char_weight, ocr_lines, OcrLine};
use std::ops::Range;

/// Frozen on activation. Avoid exposing OCR or paths in event diagnostics.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    source: HistoryItem,
    terms: Vec<String>,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OcrRequest").field("terms", &self.terms.len()).finish_non_exhaustive()
    }
}

impl Request {
    pub(super) fn new(source: &HistoryItem, text: &str, mut terms: Vec<&str>) -> Option<Self> {
        let lower = text.to_lowercase();
        terms.retain(|term| lower.contains(term));
        terms.sort_unstable();
        terms.dedup();
        (!terms.is_empty())
            .then(|| Self { source: source.clone(), terms: terms.into_iter().map(str::to_owned).collect() })
    }

    pub fn source(&self) -> &HistoryItem {
        &self.source
    }

    /// A fresh Vision pass supplies top-down pixel coordinates. A correction
    /// or a different read must never attach the old query to unrelated words.
    pub fn locate(&self, boxes: &[TextBox], width: usize, height: usize) -> Option<Hits> {
        let saved = self.source.ocr_text.as_deref()?;
        if width == 0
            || height == 0
            || boxes.is_empty()
            || boxes.iter().any(|b| {
                let r = b.rect;
                r.is_empty() || ![r.min_x(), r.min_y(), r.max_x(), r.max_y()].into_iter().all(f64::is_finite)
            })
        {
            return None;
        }
        let assembled = assemble(boxes);
        if ocr_excerpt(&assembled) != saved {
            return None;
        }
        let bounds = Rect::new(0., 0., width as f64, height as f64);
        let mut hits = Vec::new();
        let mut remaining = saved;
        let mut base = 0;
        for line in ocr_lines(boxes) {
            // assemble inserts one or two newlines between OCR rows.
            let text = remaining.trim_start_matches('\n');
            base += remaining.len() - text.len();
            let prefix = text.get(..text.len().min(line.text.len()))?;
            if prefix.is_empty() {
                break;
            }
            if !line.text.starts_with(prefix) {
                return None;
            }
            append_matches(&line, prefix, &self.terms, base, bounds, &mut hits);
            remaining = &text[prefix.len()..];
            base += prefix.chars().count();
            if remaining.is_empty() {
                break;
            }
        }
        (!hits.is_empty()).then_some(Hits { ordered: hits, current: 0 })
    }
}

/// Character offsets in the original indexed text, never in its lowercase
/// expansion. Each occurrence is one stop even when it spans two CJK runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub chars: Range<usize>,
    /// Enclosing bounds for centering when the full occurrence fits.
    pub rect: Rect,
    /// Clipped pieces in reading order. Gaps between runs are not glyphs.
    pub fragments: Vec<Rect>,
}

/// Use the same glyph advances as redaction. Prefix widths keep repeated
/// occurrences in a long run independent of the length of preceding text.
fn append_matches(line: &OcrLine, text: &str, terms: &[String], base: usize, bounds: Rect, hits: &mut Vec<Hit>) {
    let lower = text.to_lowercase();
    let mut offsets = vec![0usize];
    let mut widths = vec![0.0];
    for c in line.text.chars() {
        let n: usize = c.to_lowercase().map(char::len_utf8).sum();
        offsets.push(offsets.last().unwrap() + n);
        widths.push(widths.last().unwrap() + char_weight(c));
    }
    let mut ranges = Vec::new();
    for (pos, _) in lower.char_indices() {
        for term in terms {
            if lower[pos..].starts_with(term) {
                let start = offsets.partition_point(|&n| n <= pos) - 1;
                let end = offsets.partition_point(|&n| n < pos + term.len());
                ranges.push((start, end));
            }
        }
    }
    ranges.sort_unstable();
    ranges.dedup();
    for (start, end) in ranges {
        let first = line.segments.partition_point(|seg| seg.chars.end <= start);
        let fragments: Vec<_> = line.segments[first..]
            .iter()
            .take_while(|seg| seg.chars.start < end)
            .filter_map(|seg| {
                let r = seg.rect;
                let from = widths[seg.chars.start];
                let span = widths[seg.chars.end] - from;
                let x = |i: usize| r.min_x() + r.width() * ((widths[i] - from) / span);
                let left = x(start.max(seg.chars.start));
                let right = x(end.min(seg.chars.end));
                Rect::new(left, r.min_y(), right - left, r.height()).intersection(&bounds)
            })
            .collect();
        if let Some(rect) = fragments.iter().copied().reduce(|a, b| a.union(&b)) {
            hits.push(Hit { chars: base + start..base + end, rect, fragments });
        }
    }
}

pub struct Hits {
    ordered: Vec<Hit>,
    current: usize,
}

impl Hits {
    pub fn ordered(&self) -> &[Hit] {
        &self.ordered
    }

    pub fn current(&self) -> &Hit {
        &self.ordered[self.current]
    }

    pub fn position(&self) -> (usize, usize) {
        (self.current + 1, self.ordered.len())
    }

    pub fn advance(&mut self, forward: bool) {
        let n = self.ordered.len();
        self.current = (self.current + if forward { 1 } else { n - 1 }) % n;
    }
}

#[cfg(test)]
mod tests;
