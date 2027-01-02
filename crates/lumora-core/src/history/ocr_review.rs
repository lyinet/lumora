//! Review individual occurrences in an immutable OCR snapshot. Only a
//! completed review with corrections can produce a writable edit plan.
use std::ops::Range;

use super::{browse::indexed_text, ocr_replace::ReplacePlan, HistoryItem, Msg, OCR_TEXT_MAX_CHARS};
use crate::ocr::{self, TextBox};

pub const CONFIDENCE_THRESHOLD: f32 = 0.80;
const MAX_CORRECTION: usize = 256;

struct Candidate {
    span: Range<usize>,
    confidence: Option<f32>,
}

/// A fresh Vision reading can add evidence, never replace the indexed text.
/// Walk the same runs as assemble, including repeated words and CJK joins.
fn low_runs(text: &str, boxes: &[TextBox]) -> Vec<Candidate> {
    if boxes.is_empty() || ocr::assemble(boxes) != text {
        return Vec::new();
    }
    let mut runs = Vec::new();
    let mut tail = text;
    let mut aligned = true;
    ocr::for_each_line(boxes, |line| {
        for run in line {
            let value = run.text.trim();
            if value.is_empty() {
                continue;
            }
            tail = tail.trim_start();
            let start = text.len() - tail.len();
            let Some(rest) = tail.strip_prefix(value) else {
                aligned = false;
                return;
            };
            tail = rest;
            if let Some(score) = run.confidence.filter(|v| (0.0..CONFIDENCE_THRESHOLD).contains(v)) {
                runs.push(Candidate { span: start..start + value.len(), confidence: Some(score) });
            }
        }
    });
    if !aligned || !tail.trim().is_empty() {
        runs.clear();
    }
    runs
}

fn damaged(c: char) -> bool {
    matches!(c, '\u{fffd}' | '\u{fffc}' | '□' | '\u{e000}'..='\u{f8ff}')
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || damaged(c) || matches!(c, '\u{0300}'..='\u{036f}')
}

fn suspicious(word: &str) -> bool {
    // Inspect each run only at its left edge. "he11o" and "2OO1" may
    // have two adjacent misreads, while "A4" and "2027" have no right edge.
    fn embedded(bytes: &[u8], edge: fn(&u8) -> bool, inner: fn(&u8) -> bool) -> bool {
        bytes.windows(2).enumerate().any(|(i, pair)| {
            edge(&pair[0]) && inner(&pair[1]) && bytes[i + 2..].iter().find(|c| !inner(c)).is_some_and(edge)
        })
    }
    word.chars().any(damaged)
        || embedded(word.as_bytes(), u8::is_ascii_alphabetic, u8::is_ascii_digit)
        || embedded(word.as_bytes(), u8::is_ascii_digit, |c| matches!(c, b'O' | b'o' | b'I' | b'l'))
}

fn candidates(text: &str, boxes: &[TextBox]) -> Vec<Candidate> {
    let runs = low_runs(text, boxes);
    let mut pending = Vec::new();
    let mut first = 0;
    let mut start = 0;
    for (end, separator) in text.match_indices(|c: char| !word_char(c)).chain([(text.len(), "")]) {
        if end > start {
            while first < runs.len() && runs[first].span.end <= start {
                first += 1;
            }
            let confidence = runs[first..]
                .iter()
                .take_while(|run| run.span.start < end)
                .filter_map(|run| run.confidence)
                .min_by(f32::total_cmp);
            // Scan each source span once. Two reasons give one decision,
            // while identical words at different positions remain independent.
            if confidence.is_some() || suspicious(&text[start..end]) {
                pending.push(Candidate { span: start..end, confidence });
            }
        }
        start = end + separator.len();
    }
    pending
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub total: usize,
    pub confirmed: usize,
    pub corrected: usize,
    pub ignored: usize,
}

impl Progress {
    pub fn done(self) -> usize {
        self.confirmed + self.corrected + self.ignored
    }
}

pub struct Word<'a> {
    pub before: &'a str,
    pub value: &'a str,
    pub after: &'a str,
    /// The lowest confidence of a run covering this occurrence.
    pub confidence: Option<f32>,
}

pub enum Decision {
    Confirm,
    Correct(String),
    Ignore,
    AcceptRemaining,
}

pub struct ReviewQueue {
    source: HistoryItem,
    words: Vec<Candidate>,
    progress: Progress,
    // Already reviewed text plus the gap up to the next source span.
    prefix: String,
    chars: usize,
}

impl ReviewQueue {
    /// Called off the main thread. Missing scores are fine, missing indexed
    /// text is not. In particular, never resurrect a deliberately blank row.
    pub fn prepare(source: HistoryItem, recognize: impl FnOnce() -> Option<Vec<TextBox>>) -> Result<Self, Msg> {
        let text = indexed_text(&source).ok_or(Msg::HistoryReviewNoText)?;
        if text.chars().count() > OCR_TEXT_MAX_CHARS {
            return Err(Msg::HistoryOcrReplaceLarge);
        }
        source.check_source()?;
        let boxes = recognize().unwrap_or_default();
        source.check_source()?;
        Self::new(source, &boxes)
    }

    fn new(source: HistoryItem, boxes: &[TextBox]) -> Result<Self, Msg> {
        let text = indexed_text(&source).ok_or(Msg::HistoryReviewNoText)?;
        let words = candidates(text, boxes);
        let first = words.first().ok_or(Msg::HistoryReviewEmpty)?;
        let prefix = text[..first.span.start].to_owned();
        let chars = text.chars().count();
        let progress = Progress { total: words.len(), ..Progress::default() };
        Ok(Self { source, words, progress, prefix, chars })
    }

    pub fn source(&self) -> &HistoryItem {
        &self.source
    }

    pub fn progress(&self) -> Progress {
        self.progress
    }

    pub fn current(&self) -> Option<Word<'_>> {
        let word = self.words.get(self.progress.done())?;
        let text = self.source.ocr_text.as_deref()?;
        Some(Word {
            before: &self.prefix,
            value: &text[word.span.clone()],
            after: &text[word.span.end..],
            confidence: word.confidence,
        })
    }

    /// Invalid input leaves the cursor, edits and counters untouched.
    pub fn decide(&mut self, decision: Decision) -> Result<(), Msg> {
        let at = self.progress.done();
        let Some(word) = self.words.get(at) else { return Err(Msg::HistoryReviewEmpty) };
        let text = self.source.ocr_text.as_deref().unwrap();
        let original = &text[word.span.clone()];
        match decision {
            Decision::AcceptRemaining => {
                self.prefix.push_str(&text[word.span.start..]);
                self.progress.confirmed += self.progress.total - at;
                return Ok(());
            }
            Decision::Correct(value) => {
                let len = value.chars().count();
                if len > MAX_CORRECTION
                    || value.trim().is_empty()
                    || value == original
                    || value.contains(char::is_control)
                    || value.contains(['\u{2028}', '\u{2029}'])
                {
                    return Err(Msg::HistoryReviewInvalid);
                }
                let chars = self.chars - original.chars().count() + len;
                if chars > OCR_TEXT_MAX_CHARS {
                    return Err(Msg::HistoryOcrReplaceLarge);
                }
                self.chars = chars;
                self.prefix.push_str(&value);
                self.progress.corrected += 1;
            }
            Decision::Confirm | Decision::Ignore => {
                self.prefix.push_str(original);
                if matches!(decision, Decision::Confirm) {
                    self.progress.confirmed += 1;
                } else {
                    self.progress.ignored += 1;
                }
            }
        }
        let next = self.words.get(at + 1).map_or(text.len(), |w| w.span.start);
        self.prefix.push_str(&text[word.span.end..next]);
        Ok(())
    }

    pub fn into_plan(self) -> Option<ReplacePlan> {
        (self.progress.done() == self.progress.total && self.progress.corrected != 0)
            .then(|| ReplacePlan::corrections(self.source, self.prefix, self.progress.corrected))
    }
}

#[cfg(test)]
mod tests;
