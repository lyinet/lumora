//! Turning OCR observations into clipboard text.
//!
//! Vision returns one observation per detected text run, each with a
//! bounding box, in no guaranteed order. [`assemble`] sorts them into
//! reading order (lines top → bottom, runs left → right), joins runs with a
//! space unless both sides are CJK (Chinese and Japanese don't use spaces),
//! and leaves a blank line where the vertical gap suggests a new paragraph.

use std::ops::Range;

use crate::geometry::Rect;

/// Languages requested from Vision, in priority order.
pub const RECOGNITION_LANGUAGES: [&str; 4] = ["en-US", "zh-Hans", "zh-Hant", "ja-JP"];

/// One recognised run of text. `rect` is in any y-down space (Vision's
/// normalised boxes, flipped by the caller).
#[derive(Debug, Clone, PartialEq)]
pub struct TextBox {
    pub text: String,
    pub rect: Rect,
    /// Confidence for the entire recognised run, when the engine supplies it.
    pub confidence: Option<f32>,
}

impl TextBox {
    pub fn new(text: impl Into<String>, rect: Rect) -> Self {
        TextBox { text: text.into(), rect, confidence: None }
    }
}

/// Whether `c` belongs to a script written without spaces between words.
pub fn is_cjk(c: char) -> bool {
    // Most non-ASCII boundaries in Chinese text are unified ideographs.
    if ('\u{4E00}'..='\u{9FFF}').contains(&c) {
        return true;
    }
    matches!(c as u32,
        0x3000..=0x303F   // CJK punctuation
        | 0x3040..=0x30FF // Hiragana, Katakana
        | 0x3400..=0x4DBF // Extension A
        | 0xAC00..=0xD7AF // Hangul syllables
        | 0xF900..=0xFAFF // Compatibility ideographs
        | 0xFF00..=0xFFEF // Full-width forms
    )
}

pub(crate) fn joiner(left: &str, right: &str) -> &'static str {
    if ends_in_cjk(left) && attaches_to_cjk(right) {
        ""
    } else {
        " "
    }
}

fn ends_in_cjk(text: &str) -> bool {
    // An ASCII final byte rules out CJK without decoding either boundary.
    text.as_bytes().last().is_some_and(|b| !b.is_ascii()) && text.ends_with(is_cjk)
}

fn attaches_to_cjk(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_punctuation() || is_cjk(c))
}

/// Vertical overlap of two boxes as a fraction of the shorter one.
fn vertical_overlap(a: &Rect, b: &Rect) -> f64 {
    let top = a.min_y().max(b.min_y());
    let bottom = a.max_y().min(b.max_y());
    let shorter = a.height().min(b.height());
    if shorter <= 0.0 {
        return 0.0;
    }
    ((bottom - top) / shorter).max(0.0)
}

pub(crate) struct Line<'a> {
    pub(crate) rect: Rect,
    pub(crate) boxes: Vec<&'a TextBox>,
}

/// Uneven baselines often scramble the midpoints only within a row.
/// Allow two shifts per run plus a small initial allowance so even a
/// reversed first row of eight runs (28 shifts) needn't trigger a full
/// sort. Including the last unsuccessful insertion, work stays O(n).
fn try_local_sort(runs: &mut [(&TextBox, f64)], before: impl Fn(f64, f64) -> bool) -> bool {
    let mut shifts = 0;
    for i in 1..runs.len() {
        let run = runs[i];
        let mut j = i;
        while j > 0 && before(run.1, runs[j - 1].1) {
            runs[j] = runs[j - 1];
            j -= 1;
        }
        if j < i {
            // Finish the insertion even on fallback. Only strictly ordered
            // keys crossed, so the stable sort still sees the original ties.
            runs[j] = run;
            shifts += i - j;
            if shifts > 2 * i + 16 {
                return false;
            }
        }
    }
    true
}

#[inline]
fn has_text(b: &TextBox) -> bool {
    // Graphic ASCII and scalars starting at U+4000 cannot be whitespace.
    matches!(b.text.as_bytes(), [b'!'..=b'~' | 0xe4.., ..]) || b.text.chars().any(|c| !c.is_whitespace())
}

fn sorted_runs(boxes: &[TextBox]) -> Vec<(&TextBox, f64)> {
    sorted_runs_with(boxes, |_| {})
}

fn sorted_runs_with(boxes: &[TextBox], mut visit: impl FnMut(&TextBox)) -> Vec<(&TextBox, f64)> {
    let mut sorted = Vec::with_capacity(boxes.len());
    sorted.extend(boxes.iter().filter(|b| has_text(b)).map(|b| {
        visit(b);
        (b, b.rect.mid().y)
    }));
    let descending = matches!(sorted.as_slice(), [first, .., last] if first.1.total_cmp(&last.1).is_gt());
    let ordered = if descending {
        try_local_sort(&mut sorted, |a, b| a.total_cmp(&b).is_gt())
    } else {
        try_local_sort(&mut sorted, |a, b| a.total_cmp(&b).is_lt())
    };
    if !ordered {
        sorted.sort_by(|a, b| a.1.total_cmp(&b.1));
    } else if descending {
        // Reverse the rows, preserving input order at equal midpoints.
        sorted.reverse();
        for row in sorted.chunk_by_mut(|a, b| a.1.total_cmp(&b.1).is_eq()) {
            row.reverse();
        }
    }
    sorted
}

/// Group observations into lines in reading order.
pub(crate) fn lines(boxes: &[TextBox]) -> Vec<Line<'_>> {
    group_lines(sorted_runs(boxes))
}

fn group_lines(mut sorted: Vec<(&TextBox, f64)>) -> Vec<Line<'_>> {
    // Midpoints are ordered, but a taller box can still reach back up.
    // Bound the top of *all* remaining boxes before retiring any lines.
    let mut top = f64::INFINITY;
    for (b, y) in sorted.iter_mut().rev() {
        *y = b.rect.min_y();
        top = if y.is_nan() { f64::NEG_INFINITY } else { top.min(*y) };
        *y = top;
    }
    let mut out: Vec<Line> = Vec::new();
    let mut active = Vec::<usize>::new();
    let mut runs = sorted.into_iter().peekable();
    while let Some((b, top)) = runs.next() {
        // Retain creation order so equal overlaps still pick the last line.
        active.retain(|&i| {
            let bottom = out[i].rect.max_y();
            bottom.is_nan() || bottom > top
        });
        let best = active
            .iter()
            .map(|&i| (vertical_overlap(&out[i].rect, &b.rect), i))
            .filter(|(o, _)| *o >= 0.5)
            .max_by(|a, b| a.0.total_cmp(&b.0));
        match best {
            Some((_, i)) => {
                let line = &mut out[i];
                line.rect = line.rect.union(&b.rect);
                line.boxes.push(b);
            }
            None => {
                active.push(out.len());
                // Reserve extra slots only if another run can reach this line.
                let may_join = runs.peek().is_some_and(|(_, top)| *top < b.rect.max_y());
                let mut boxes = Vec::with_capacity(if may_join { 4 } else { 1 });
                boxes.push(b);
                out.push(Line { rect: b.rect, boxes });
            }
        }
    }
    for l in &mut out {
        l.boxes.sort_by(|a, b| a.rect.min_x().total_cmp(&b.rect.min_x()));
    }
    out.sort_by(|a, b| a.rect.min_y().total_cmp(&b.rect.min_y()));
    out
}

fn separate_lines(sorted: &[(&TextBox, f64)]) -> bool {
    // Vision often returns one observation per complete line. Check the
    // entire page first, since a later tall box could join an earlier row.
    sorted.windows(2).all(|pair| {
        let a = &pair[0].0.rect;
        let next = pair[1].0.rect.min_y();
        a.min_y().total_cmp(&next).is_le() && a.max_y() <= next
    })
}

/// Visit one line at a time in the same reading order as `assemble`.
pub(crate) fn for_each_line(boxes: &[TextBox], mut visit: impl FnMut(&[&TextBox])) {
    let sorted = sorted_runs(boxes);
    if separate_lines(&sorted) {
        for (b, _) in sorted {
            visit(std::slice::from_ref(&b));
        }
    } else if let Some(rows) = contiguous_rows(&sorted) {
        // Only the current row needs storage. Preserve input order at equal x.
        let mut runs = Vec::new();
        for row in rows {
            runs.clear();
            runs.extend(sorted[row.runs].iter().map(|(b, _)| *b));
            runs.sort_by(|a, b| a.rect.min_x().total_cmp(&b.rect.min_x()));
            visit(&runs);
        }
    } else {
        for line in group_lines(sorted) {
            visit(&line.boxes);
        }
    }
}

struct Row {
    rect: Rect,
    runs: Range<usize>,
}

/// Disjoint rows can borrow consecutive slices of the sorted buffer. Check
/// the whole page before sorting by x so a late, tall box can still trigger
/// the general matcher with the original midpoint ties intact.
fn contiguous_rows(sorted: &[(&TextBox, f64)]) -> Option<Vec<Row>> {
    let mut rows = Vec::new();
    let mut previous_bottom = f64::NEG_INFINITY;
    let mut start = 0;
    let mut rect = sorted.first()?.0.rect;
    for (i, (b, _)) in sorted.iter().enumerate() {
        let r = &b.rect;
        // Only positive spans can guarantee strictly increasing row tops.
        if !(r.min_y() >= previous_bottom && r.max_y() > r.min_y() && r.max_y().is_finite() && r.max_x() > r.min_x()) {
            return None;
        }
        // For a full overlap we can skip union only if reconstructing the
        // height from the edges would be exact. Assembly ignores the width.
        if i == 0 || (r.min_y() == rect.min_y() && r.height() == rect.height() && r.max_y() - r.min_y() == r.height()) {
            continue;
        }
        if r.min_y() >= rect.max_y() {
            rows.push(Row { rect, runs: start..i });
            previous_bottom = rect.max_y();
            start = i;
            rect = *r;
        } else {
            // The span checks exclude NaNs. Order each pair of edges once
            // for both the overlap (inner) and paragraph spacing (outer).
            let ordered = |a, b| if a < b { (a, b) } else { (b, a) };
            let (top, inner_top) = ordered(r.min_y(), rect.min_y());
            let (inner_bottom, bottom) = ordered(r.max_y(), rect.max_y());
            // Double the overlap instead of halving a possibly subnormal
            // height. The general matcher still needs the full ratio.
            if 2.0 * (inner_bottom - inner_top) < rect.height().min(r.height()) {
                return None;
            }
            rect.origin.y = top;
            rect.size.height = bottom - top;
        }
    }
    rows.push(Row { rect, runs: start..sorted.len() });
    Some(rows)
}

/// Whole lines often arrive in reading order or its reverse. Validate the
/// entire page before joining so a late overlap still uses the stable sort.
fn ordered_lines<'a>(boxes: impl Iterator<Item = &'a TextBox> + Clone) -> Option<String> {
    let mut bottom = f64::NEG_INFINITY;
    let mut capacity = 0;
    for b in boxes.clone() {
        let r = &b.rect;
        // Strictly interior midpoints exclude ties, even with rounded edges.
        let mid = r.mid().y;
        if !(r.min_y() >= bottom && r.min_y() < mid && mid < r.max_y()) {
            return None;
        }
        if !has_text(b) {
            return None;
        }
        bottom = r.max_y();
        capacity += b.text.len() + 2;
    }
    Some(join_whole_lines(boxes, capacity))
}

/// Disjoint, aligned rows can be put in reading order independently.
fn aligned_rows<'a>(rows: impl Iterator<Item = &'a [TextBox]>) -> Option<String> {
    let mut lines = Vec::new();
    let mut bottom = f64::NEG_INFINITY;
    let mut capacity = 0;
    for row in rows {
        let r = &row[0].rect;
        let mid = r.mid().y;
        // Interior midpoints keep the stable sort from interleaving rows.
        if !(r.min_y() >= bottom && r.min_y() < mid && mid < r.max_y() && r.max_y().is_finite()) {
            return None;
        }
        bottom = r.max_y();
        for b in row {
            if !(b.rect.height() == r.height() && b.rect.max_x() > b.rect.min_x()) {
                return None;
            }
            capacity += b.text.len() + 2;
        }
        // At least one run must survive trimming or the paragraph gaps change.
        let mut visible = row.iter().filter(|b| has_text(b));
        visible.next()?;
        // Pixel conversion may round a union's height. Every run has
        // the same vertical span, so one union suffices if its bottom
        // stays fixed. Preserve that height for the paragraph median.
        let mut rect = *r;
        // One surviving run keeps its original height, even on a padded row.
        if bottom - r.min_y() != r.height() && visible.next().is_some() {
            rect = r.union(&row[1].rect);
            if rect.max_y() != bottom || vertical_overlap(r, &row[1].rect) < 0.5 {
                return None;
            }
        }
        lines.push((rect, row));
    }
    // Only unordered rows need a scratch buffer. Reuse it across the page.
    let mut scratch: Vec<&TextBox> = Vec::new();
    Some(join_rows(lines.iter().map(|(rect, row)| (rect, *row)), capacity, |out, row| {
        let descending = |p: &[TextBox]| p[0].rect.min_x().total_cmp(&p[1].rect.min_x()).is_gt();
        // Equal x positions must retain input order, even in a descending row.
        if row.windows(2).all(|p| !descending(p)) {
            append_runs(out, row.iter());
        } else if row.windows(2).all(descending) {
            append_runs(out, row.iter().rev());
        } else {
            scratch.clear();
            scratch.extend(row);
            scratch.sort_by(|a, b| a.rect.min_x().total_cmp(&b.rect.min_x()));
            append_runs(out, scratch.iter().copied());
        }
    }))
}

/// Join observations into text in reading order.
pub fn assemble(boxes: &[TextBox]) -> String {
    let ordered = match boxes {
        [a, b, ..] if a.rect.max_y() <= b.rect.min_y() => ordered_lines(boxes.iter()),
        [a, b, ..] if b.rect.max_y() <= a.rect.min_y() => ordered_lines(boxes.iter().rev()),
        _ => None,
    };
    if let Some(text) = ordered {
        return text;
    }
    if let [first, .., last] = boxes {
        let rows = boxes.chunk_by(|a, b| a.rect.min_y() == b.rect.min_y());
        let aligned =
            if first.rect.min_y() > last.rect.min_y() { aligned_rows(rows.rev()) } else { aligned_rows(rows) };
        if let Some(text) = aligned {
            return text;
        }
    }
    // Count visible bytes and separators while the input is still in page order.
    let mut capacity = 0;
    let mut sorted = sorted_runs_with(boxes, |b| capacity += b.text.len() + 2);
    if separate_lines(&sorted) {
        return join_whole_lines(sorted.iter().map(|(b, _)| *b), capacity);
    }
    if let Some(rows) = contiguous_rows(&sorted) {
        for row in &rows {
            sorted[row.runs.clone()].sort_by(|a, b| a.0.rect.min_x().total_cmp(&b.0.rect.min_x()));
        }
        return join_lines(
            rows.iter().map(|row| (&row.rect, sorted[row.runs.clone()].iter().map(|(b, _)| *b))),
            capacity,
        );
    }
    let lines = group_lines(sorted);
    join_lines(lines.iter().map(|line| (&line.rect, line.boxes.iter().copied())), capacity)
}

fn trim_run(text: &str) -> &str {
    match text.as_bytes() {
        [b'!'..=b'~'] | [b'!'..=b'~', .., b'!'..=b'~'] => text,
        // Both edges start at U+4000 or higher, beyond the last space.
        [0xe4..=0xef, .., 0xe4..=0xef, _, _] => text,
        // U+3000 is the only whitespace scalar in this range.
        [0xe3..=0xef, _, _] if text != "\u{3000}" => text,
        _ => text.trim(),
    }
}

// A whole line needs trimming, but neither edge can affect another run.
fn join_whole_lines<'a>(lines: impl Iterator<Item = &'a TextBox> + Clone, capacity: usize) -> String {
    join_rows(lines.map(|b| (&b.rect, b.text.as_str())), capacity, |out, text| out.push_str(trim_run(text)))
}

fn join_lines<'a, I: Iterator<Item = &'a TextBox>>(
    lines: impl Iterator<Item = (&'a Rect, I)> + Clone,
    capacity: usize,
) -> String {
    join_rows(lines, capacity, append_runs)
}

fn join_rows<'a, R>(
    lines: impl Iterator<Item = (&'a Rect, R)> + Clone,
    capacity: usize,
    mut append: impl FnMut(&mut String, R),
) -> String {
    let mut heights = lines.clone().map(|(rect, _)| rect.height());
    let Some(first) = heights.next() else { return String::new() };
    let median = if heights.all(|h| h == first) {
        first
    } else {
        let mut heights: Vec<_> = lines.clone().map(|(rect, _)| rect.height()).collect();
        let middle = heights.len() / 2;
        *heights.select_nth_unstable_by(middle, f64::total_cmp).1
    };
    let gap = median * 0.9;
    let mut out = String::with_capacity(capacity);
    let mut prev: Option<&Rect> = None;
    for (rect, runs) in lines {
        if let Some(p) = prev {
            out.push_str(if rect.min_y() - p.max_y() > gap { "\n\n" } else { "\n" });
        }
        append(&mut out, runs);
        prev = Some(rect);
    }
    out
}

// In valid UTF-8 these prefixes cover exactly U+4E00..=U+9FFF and
// U+3040..=U+30FF. Other scripts and punctuation still use is_cjk.
fn common_cjk(lead: u8, second: u8) -> bool {
    matches!((lead, second), (0xe5..=0xe9, _) | (0xe4, 0xb8..) | (0xe3, 0x81..=0x83))
}

fn append_runs<'a>(out: &mut String, runs: impl Iterator<Item = &'a TextBox>) {
    let start = out.len();
    // Carry the last visible edge within this row. Blanks leave it intact.
    let mut prev_cjk = false;
    for b in runs {
        let text = b.text.as_str();
        let bytes = text.as_bytes();
        // Printable ASCII edges need neither trimming nor a final UTF-8
        // lookup. Interior characters can belong to any script.
        if let [first @ b'!'..=b'~'] | [first @ b'!'..=b'~', .., b'!'..=b'~'] = bytes {
            if out.len() != start && !(prev_cjk && first.is_ascii_punctuation()) {
                out.push(' ');
            }
            if bytes.len() == 1 {
                out.push(char::from(*first));
            } else {
                out.push_str(text);
            }
            prev_cjk = false;
            continue;
        }
        // A matching lead three bytes from the end starts the final scalar.
        // Neither edge needs trimming, regardless of the word's interior.
        let cjk = match bytes {
            [a, b, _] => common_cjk(*a, *b),
            [a, b, _, .., x, y, _] => common_cjk(*a, *b) && common_cjk(*x, *y),
            _ => false,
        };
        if cjk {
            if out.len() != start && !prev_cjk {
                out.push(' ');
            }
            out.push_str(text);
            prev_cjk = true;
            continue;
        }
        let t = trim_run(text);
        if t.is_empty() {
            continue;
        }
        let (attach, last_cjk) = match t.as_bytes() {
            // One three-byte scalar, even after trimming. Classify it once
            // for both edges instead of decoding it again on the next run.
            [0xe0..=0xef, _, _] => {
                let cjk = t.starts_with(is_cjk);
                (prev_cjk && cjk, cjk)
            }
            _ => (prev_cjk && attaches_to_cjk(t), ends_in_cjk(t)),
        };
        if out.len() != start && !attach {
            out.push(' ');
        }
        out.push_str(t);
        prev_cjk = last_cjk;
    }
}

/// A one- or two-line preview for the toast: the first non-empty lines,
/// truncated to `max_chars` characters with an ellipsis.
pub fn preview(text: &str, max_chars: usize) -> String {
    let flat: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(2).collect();
    let joined = flat.join(" ");
    if joined.chars().count() <= max_chars {
        let more = text.lines().filter(|l| !l.trim().is_empty()).count() > flat.len();
        return if more { format!("{joined} …") } else { joined };
    }
    let cut: String = joined.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// One editor's OCR result, so Vision runs once per capture rather than once
/// for auto-redaction, again for Smart Redact and again for every AI task.
///
/// Recognition always reads the editor's unannotated base image, so the
/// cache is keyed by that image (`base` = any stable identity, such as the
/// image's address) and is dropped when the base changes. Edits and the crop
/// do not re-run Vision: they are applied to the cached boxes on every use
/// by [`visible_boxes`], so a cached result can never show text the user
/// has since cropped away or redacted.
#[derive(Debug, Default, Clone)]
pub struct OcrCache {
    entry: Option<(usize, std::sync::Arc<Vec<TextBox>>)>,
}

impl OcrCache {
    /// The boxes recognised on `base` (pixels, y down), if cached.
    pub fn get(&self, base: usize) -> Option<std::sync::Arc<Vec<TextBox>>> {
        match &self.entry {
            Some((b, boxes)) if *b == base => Some(boxes.clone()),
            _ => None,
        }
    }

    /// Remember `boxes` for `base`, replacing whatever was there.
    pub fn store(&mut self, base: usize, boxes: std::sync::Arc<Vec<TextBox>>) {
        self.entry = Some((base, boxes));
    }

    /// Forget the cached result (the base image changed).
    pub fn invalidate(&mut self) {
        self.entry = None;
    }

    pub fn is_cached(&self) -> bool {
        self.entry.is_some()
    }
}

/// Share of a text box that a redaction must cover before the whole box is
/// treated as hidden. Low on purpose: a line with a redacted e-mail address
/// in it is dropped entirely rather than sent to an AI provider.
pub const HIDDEN_COVERAGE: f64 = 0.1;

/// The boxes (pixels of the base, y down) a reader of the edited image would
/// still see: boxes that overlap `crop` (points; `None` = whole image) and
/// are less than [`HIDDEN_COVERAGE`] covered by the `hidden` rects (points,
/// e.g. Redact annotations).
pub fn visible_boxes(boxes: &[TextBox], scale: f64, crop: Option<Rect>, hidden: &[Rect]) -> Vec<TextBox> {
    let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    boxes
        .iter()
        .filter(|b| {
            let r = b.rect.normalized();
            let pt = Rect::new(r.min_x() / s, r.min_y() / s, r.width() / s, r.height() / s);
            if let Some(c) = crop {
                match pt.intersection(&c.normalized()) {
                    Some(i) if i.area() > 0.0 => {}
                    _ => return false,
                }
            }
            let area = pt.area();
            if area <= 0.0 {
                return hidden.iter().all(|h| !h.normalized().contains(pt.origin));
            }
            let covered: f64 = hidden.iter().filter_map(|h| pt.intersection(&h.normalized())).map(|i| i.area()).sum();
            covered / area < HIDDEN_COVERAGE
        })
        .cloned()
        .collect()
}

/// OCR for AI writing must follow the same privacy rules as Smart Redact.
/// Even a small overlap can hide a word in the unedited cached line.
pub fn visible_in_document(boxes: &[TextBox], scale: f64, doc: &crate::annotate::Document) -> Vec<TextBox> {
    crate::redact::RedactionScope::from_document(doc).for_ai(boxes, scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tb(t: &str, x: f64, y: f64, w: f64) -> TextBox {
        TextBox::new(t, Rect::new(x, y, w, 0.04))
    }

    #[test]
    fn sorts_into_reading_order() {
        let boxes = vec![tb("world", 0.4, 0.1, 0.2), tb("second line", 0.1, 0.15, 0.4), tb("Hello", 0.1, 0.1, 0.2)];
        assert_eq!(assemble(&boxes), "Hello world\nsecond line");
    }

    #[test]
    fn midpoint_ties_survive_local_moves_and_late_sort_fallback() {
        for direction in [1.0, -1.0] {
            // The first two rows need local moves. A reversed middle
            // section exhausts the shift budget after some moves succeed.
            let mut boxes: Vec<_> = (0..16)
                .flat_map(|row| [0, 2, 1, 2].map(move |dy| 10 * row + dy))
                .enumerate()
                .map(|(i, y)| TextBox::new(i.to_string(), Rect::new(0.0, direction * y as f64, 1.0, 6.0)))
                .collect();
            for disorder in [false, true] {
                if disorder {
                    boxes[8..56].reverse();
                }
                let mut expected: Vec<_> = boxes.iter().collect();
                expected.sort_by(|a, b| a.rect.mid().y.total_cmp(&b.rect.mid().y));
                let actual: Vec<_> = sorted_runs(&boxes).into_iter().map(|(b, _)| b).collect();
                assert_eq!(actual, expected);
            }
        }
    }

    #[test]
    fn reversed_first_row_stays_local_and_fallback_keeps_the_last_insertion() {
        for direction in [1.0, -1.0] {
            let boxes: Vec<_> = [8, 7, 6, 5, 4, 3, 2, 1, 0, 0, 20]
                .into_iter()
                .enumerate()
                .map(|(i, y)| TextBox::new(i.to_string(), Rect::new(0.0, direction * y as f64, 1.0, 10.0)))
                .collect();
            let runs: Vec<_> = boxes.iter().map(|b| (b, b.rect.mid().y)).collect();
            let before = |a: f64, b: f64| (direction * a).total_cmp(&(direction * b)).is_lt();
            let mut row = runs[..8].to_vec();
            assert!(try_local_sort(&mut row, before));
            assert!(row.iter().map(|r| r.0).eq(boxes[..8].iter().rev()));

            // The ninth run crosses the whole prefix and exhausts the budget.
            let mut partial = runs.clone();
            assert!(!try_local_sort(&mut partial, before));
            assert_eq!(partial[0], runs[8]);
            let mut expected = runs;
            expected.sort_by(|a, b| a.1.total_cmp(&b.1));
            assert_eq!(sorted_runs(&boxes), expected);
        }
    }

    #[test]
    fn one_late_run_can_cross_a_long_ordered_prefix() {
        let mut boxes: Vec<_> = (0..48).map(|i| tb("line", 0.0, i as f64 * 0.05, 0.1)).collect();
        boxes.insert(47, tb("late", 0.2, 0.0, 0.1));
        let mut runs: Vec<_> = boxes.iter().map(|b| (b, b.rect.mid().y)).collect();
        assert!(try_local_sort(&mut runs, |a, b| a.total_cmp(&b).is_lt()));
        assert_eq!(runs[1].0.text, "late");
        assert_eq!(assemble(&boxes), format!("line late{}", "\nline".repeat(47)));
    }

    #[test]
    fn contiguous_rows_match_overlap_cutoff_in_both_directions() {
        let unit = f64::from_bits(1);
        for (height, offset, together) in [
            (2.0, f64::from_bits(1.0f64.to_bits() - 1), true),
            (2.0, 1.0, true),
            (2.0, f64::from_bits(1.0f64.to_bits() + 1), false),
            // Halving five subnormal units rounds down to two.
            (5.0 * unit, 3.0 * unit, false),
            (5.0 * unit, 2.0 * unit, true),
        ] {
            let mut boxes = [
                TextBox::new("後", Rect::new(2.0, 0.0, 1.0, height)),
                TextBox::new("前", Rect::new(0.0, offset, 1.0, height)),
            ];
            for _ in 0..2 {
                let grouped = lines(&boxes);
                assert_eq!(grouped.len(), if together { 1 } else { 2 });
                assert_eq!(contiguous_rows(&sorted_runs(&boxes)).is_some(), together);
                let expected = join_lines(grouped.iter().map(|line| (&line.rect, line.boxes.iter().copied())), 0);
                assert_eq!(assemble(&boxes), expected);
                let mut visited = grouped.iter();
                for_each_line(&boxes, |row| assert_eq!(row, visited.next().unwrap().boxes));
                assert!(visited.next().is_none());
                boxes.reverse();
            }
        }
    }

    #[test]
    fn uneven_rows_match_full_unions_near_the_paragraph_threshold() {
        let run = |s, x, y, h| TextBox::new(s, Rect::new(x, y, 4.0, h));
        for top in [18.99, 19.0, 19.01] {
            let mut boxes = [
                run("後", 5.0, 2.0, 8.0),
                run("前", 0.0, 0.0, 9.0),
                run("!", 10.0, 1.0, 7.0),
                run("end", 0.0, top, 9.0),
            ];
            let expected = if top > 19.0 { "前後!\n\nend" } else { "前後!\nend" };
            for _ in 0..2 {
                assert_eq!(assemble(&boxes), expected);
                let mut visited = Vec::new();
                for_each_line(&boxes, |row| visited.push(row.iter().map(|b| b.text.as_str()).collect::<String>()));
                assert_eq!(visited, ["前後!", "end"]);
                boxes.reverse();
            }
        }
    }

    #[test]
    fn slightly_skewed_runs_share_a_line() {
        let boxes = vec![tb("a", 0.0, 0.100, 0.1), tb("b", 0.2, 0.112, 0.1), tb("c", 0.4, 0.124, 0.1)];
        assert_eq!(assemble(&boxes), "a b c");
    }

    #[test]
    fn later_tall_box_can_reach_above_an_intervening_run() {
        let boxes = [
            TextBox::new("first", Rect::new(0.0, 0.0, 10.0, 10.0)),
            TextBox::new("flat", Rect::new(0.0, 15.0, 10.0, 0.0)),
            TextBox::new("tall", Rect::new(20.0, 5.0, 10.0, 30.0)),
        ];
        // Exactly half of the first box, despite the later midpoint.
        assert_eq!(assemble(&boxes), "first tall\nflat");
    }

    #[test]
    fn bottom_up_rows_keep_the_order_of_tied_runs() {
        let mut boxes = vec![
            tb("last", 0.0, 0.8, 0.1),
            tb("B", 0.2, 0.4, 0.1),
            tb("C", 0.2, 0.4, 0.1),
            tb("A", 0.0, 0.4, 0.1),
            tb("first", 0.0, 0.1, 0.1),
        ];
        let expected = "first\n\nA B C\n\nlast";
        assert_eq!(assemble(&boxes), expected);
        // The endpoints still look bottom-up, but the middle needs a stable sort.
        boxes.swap(0, 3);
        assert_eq!(assemble(&boxes), expected);
    }

    #[test]
    fn equal_overlap_uses_the_last_matching_line() {
        let boxes = [
            TextBox::new("first", Rect::new(0.0, 0.0, 10.0, 10.0)),
            TextBox::new("second", Rect::new(0.0, 12.0, 10.0, 10.0)),
            TextBox::new("tall", Rect::new(20.0, 0.0, 10.0, 48.0)),
        ];
        assert_eq!(assemble(&boxes), "first\nsecond tall");
    }

    #[test]
    fn cjk_runs_join_without_spaces() {
        let boxes = vec![tb("你好", 0.0, 0.1, 0.1), tb("世界", 0.2, 0.1, 0.1), tb("OK", 0.4, 0.1, 0.1)];
        assert_eq!(assemble(&boxes), "你好世界 OK");
        let jp = vec![tb("こんにちは", 0.0, 0.1, 0.2), tb("、世界", 0.3, 0.1, 0.1)];
        assert_eq!(assemble(&jp), "こんにちは、世界");
    }

    #[test]
    fn single_glyphs_keep_spacing_after_trimming_in_both_directions() {
        let words = ["A", "1", ",", "截", "图", "擷", "取", "!", "。", "é", "한", "?", "🦀", "~"];
        let expected = "A 1 , 截图擷取! 。 é 한? 🦀 ~";
        for padding in ["", " ", "\u{3000}", "\u{a0}"] {
            let mut boxes: Vec<_> = words
                .iter()
                .enumerate()
                .map(|(i, w)| tb(&format!("{padding}{w}{padding}"), i as f64, 0.0, 1.0))
                .collect();
            assert_eq!(assemble(&boxes), expected);
            boxes.reverse();
            assert_eq!(assemble(&boxes), expected);
        }
    }

    #[test]
    fn spacing_tracks_the_previous_visible_run_within_each_row() {
        // Mix single scalars, different leading and trailing scripts and
        // empty runs. Compute expected spacing directly from Unicode scalars.
        let glyphs =
            ["", " ", "\u{3000}", "!", "！", "1", "A", "字", "あ", "한", "。", "é", "🦀", "𠀀", "\u{a000}", "\u{ffff}"];
        let mixed = ["あ漢", "A漢", "字B", " A ", "\t字\u{a0}", "。!", "!字", "字 字", "\u{3000}。"];
        let runs: Vec<_> = glyphs.into_iter().chain(mixed).map(|w| tb(w, 0.0, 0.0, 1.0)).collect();
        for a in &runs {
            for b in &runs {
                for c in &runs {
                    let row = [a, b, c];
                    let mut expected = String::from("前\n");
                    let mut previous = None;
                    for t in row.map(|r| r.text.trim()).into_iter().filter(|t| !t.is_empty()) {
                        if let Some(left) = previous {
                            let right = t.chars().next().unwrap();
                            if !is_cjk(left) || !(right.is_ascii_punctuation() || is_cjk(right)) {
                                expected.push(' ');
                            }
                        }
                        expected.push_str(t);
                        previous = t.chars().next_back();
                    }
                    let mut actual = String::from("前\n");
                    append_runs(&mut actual, row.into_iter());
                    assert_eq!(actual, expected, "{row:?}");
                }
            }
        }
    }

    #[test]
    fn common_cjk_prefixes_match_the_scalar_ranges() {
        // Exhaust every three-byte scalar, including all prefix boundaries.
        for c in '\u{800}'..='\u{ffff}' {
            let mut buf = [0; 4];
            let text = c.encode_utf8(&mut buf);
            let bytes = text.as_bytes();
            let fast = common_cjk(bytes[0], bytes[1]);
            assert_eq!(fast, matches!(c, '\u{3040}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}'), "{c:?}");
            if fast {
                assert!(is_cjk(c) && !c.is_whitespace());
            }
            assert_eq!(trim_run(text), text.trim());
        }
    }

    #[test]
    fn run_edges_match_unicode_trim_and_spacing() {
        let edges = [
            "", " ", "\t", "\u{b}", "\u{85}", "\u{a0}", "\u{1680}", "\u{200a}", "\u{2028}", "\u{202f}", "\u{205f}",
            "\u{2fff}", "\u{3000}", "、", "か", "\u{3fff}", "\u{4000}", "\u{4dff}", "一", "\u{9fff}", "\u{303f}",
            "\u{3040}", "\u{30ff}", "\u{3100}", "한글", "\u{a000}", "한", "\u{ffff}", "𠀀", "a", "!",
        ];
        for left in edges {
            for right in edges {
                for middle in ["", " ", "字", "🦀"] {
                    let raw = format!("{left}{middle}{right}");
                    let boxes = [tb("前", 0.0, 0.0, 1.0), tb(&raw, 1.0, 0.0, 1.0), tb("後", 2.0, 0.0, 1.0)];
                    let t = raw.trim();
                    assert_eq!(trim_run(&raw), t, "{raw:?}");
                    assert_eq!(has_text(&boxes[1]), !t.is_empty(), "{raw:?}");
                    let expected = if t.is_empty() {
                        "前後".to_string()
                    } else {
                        format!("前{}{t}{}後", joiner("前", t), joiner(t, "後"))
                    };
                    let mut actual = String::new();
                    append_runs(&mut actual, boxes.iter());
                    assert_eq!(actual, expected, "{raw:?}");
                }
            }
        }
    }

    #[test]
    fn joiner_preserves_ascii_and_unicode_boundaries() {
        for left in ["", "A", "文", "は", "한", "é", "🦀", "a。", "文!"] {
            for byte in 0..=127u8 {
                let right = char::from(byte).to_string();
                let attach = left.ends_with(is_cjk) && byte.is_ascii_punctuation();
                assert_eq!(joiner(left, &right), if attach { "" } else { " " });
            }
            assert_eq!(joiner(left, ""), " ");
            assert_eq!(joiner(left, "字"), if left.ends_with(is_cjk) { "" } else { " " });
        }
    }

    #[test]
    fn big_gaps_become_paragraph_breaks() {
        let boxes = vec![tb("Title", 0.0, 0.1, 0.2), tb("Body one", 0.0, 0.25, 0.3), tb("Body two", 0.0, 0.295, 0.3)];
        assert_eq!(assemble(&boxes), "Title\n\nBody one\nBody two");
    }

    #[test]
    fn ordered_pages_preserve_trim_touching_edges_and_upper_median_in_both_directions() {
        let mut boxes = [
            TextBox::new("　起點 ", Rect::new(0.0, 0.0, 8.0, 2.0)),
            TextBox::new("B", Rect::new(0.0, 2.0, 8.0, 25.0)),
            TextBox::new(" C\t", Rect::new(0.0, 36.0, 8.0, 10.0)),
            TextBox::new("结尾", Rect::new(0.0, 56.0, 8.0, 3.0)),
        ];
        // A gap of 9 equals the threshold. Only the gap of 10 starts a paragraph.
        let expected = "起點\nB\nC\n\n结尾";
        assert_eq!(ordered_lines(boxes.iter()).as_deref(), Some(expected));
        assert_eq!(assemble(&boxes), expected);
        boxes.reverse();
        assert_eq!(assemble(&boxes), expected);
    }

    #[test]
    fn assembly_trims_unicode_and_ascii_edges_on_whole_lines_and_split_runs() {
        for padding in ["", " ", "\t", "\u{b}", "\u{a0}", "\u{2003}", "\u{3000}"] {
            for word in ["x", "!文字~", "中英", "A　B"] {
                for text in [format!("{padding}{word}"), format!("{word}{padding}")] {
                    let first = tb(&text, 0.0, 0.0, 0.2);
                    let next = tb("end", 0.3, 0.05, 0.1);
                    assert_eq!(assemble(&[first.clone(), next]), format!("{word}\nend"));
                    assert_eq!(assemble(&[first, tb("end", 0.3, 0.0, 0.1)]), format!("{word} end"));
                }
            }
        }
    }

    #[test]
    fn ordered_pages_fall_back_on_late_overlaps_blanks_and_rounded_midpoints() {
        let mut boxes = [
            TextBox::new("one", Rect::new(0.0, 0.0, 8.0, 10.0)),
            TextBox::new("two", Rect::new(0.0, 10.0, 8.0, 10.0)),
            TextBox::new("three", Rect::new(9.0, 15.0, 8.0, 10.0)),
        ];
        assert!(ordered_lines(boxes.iter()).is_none());
        assert_eq!(assemble(&boxes), "one\ntwo three");
        boxes[2] = TextBox::new("\u{2003}\t", Rect::new(0.0, 20.0, 8.0, 10.0));
        assert_eq!(assemble(&boxes), "one\ntwo");
        boxes[2] = TextBox::new("far", Rect::new(0.0, 1e16, 8.0, 2.0));
        assert!(ordered_lines(boxes.iter()).is_none());
        assert_eq!(assemble(&boxes), "one\ntwo\n\nfar");
    }

    #[test]
    fn separated_lines_ignore_blanks_and_use_the_upper_median_height() {
        let boxes = [
            TextBox::new(" C ", Rect::new(1.0, 36.0, 1.0, 10.0)),
            TextBox::new("D", Rect::new(1.0, 56.0, 1.0, 3.0)),
            TextBox::new("  ", Rect::new(0.0, 0.0, 1.0, 70.0)),
            TextBox::new("A", Rect::new(0.0, 0.0, 1.0, 2.0)),
            TextBox::new("B", Rect::new(1.0, 2.0, 1.0, 25.0)),
        ];
        // Median 10. A gap of exactly 9 still uses a single newline.
        assert_eq!(assemble(&boxes), "A\nB\nC\n\nD");
    }

    #[test]
    fn touching_rows_preserve_ties_punctuation_and_paragraphs() {
        let boxes = [
            TextBox::new(" end ", Rect::new(0.0, 35.0, 8.0, 10.0)),
            TextBox::new("B", Rect::new(0.0, 15.0, 8.0, 10.0)),
            TextBox::new("A", Rect::new(0.0, 10.0, 8.0, 10.0)),
            TextBox::new("　\t\n", Rect::new(0.0, 0.0, 8.0, 80.0)),
            TextBox::new("!", Rect::new(20.0, 0.0, 8.0, 10.0)),
            TextBox::new(" 前", Rect::new(0.0, 0.0, 8.0, 10.0)),
            TextBox::new("後　", Rect::new(0.0, 0.0, 8.0, 10.0)),
        ];
        // A and B overlap by exactly half. Their union touches the first row.
        assert_eq!(assemble(&boxes), "前後!\nA B\n\nend");
    }

    #[test]
    fn aligned_runs_keep_the_rounded_union_height_for_paragraphs() {
        // Adjacent representable coordinates are two apart at this scale.
        let y = 2.0_f64.powi(53);
        let boxes = [
            TextBox::new("A", Rect::new(0.0, y, 8.0, 2.5)),
            TextBox::new("B", Rect::new(9.0, y, 8.0, 2.5)),
            TextBox::new("C", Rect::new(0.0, y + 4.0, 8.0, 2.0)),
        ];
        // Union rounds the height to 2. A gap of 2 exceeds 0.9 × 2 but not 0.9 × 2.5.
        assert_eq!(assemble(&boxes), "A B\n\nC");
    }

    #[test]
    fn split_rows_handle_both_directions_touching_edges_and_mixed_heights() {
        let run = |s, x, y, h| TextBox::new(s, Rect::new(x, y, 8.0, h));
        let rows = [
            vec![run("　前", 0.0, 0.0, 8.0), run("後", 8.0, 0.0, 8.0), run("!", 16.0, 0.0, 8.0)],
            vec![run("middle", 0.0, 8.0, 12.0)],
            vec![run("last", 0.0, 30.0, 10.0), run(" row ", 8.0, 30.0, 10.0)],
        ];
        let expected = "前後!\nmiddle\n\nlast row";
        for bottom_up in [false, true] {
            for right_first in [false, true] {
                let mut input = rows.clone();
                if bottom_up {
                    input.reverse();
                }
                if right_first {
                    for row in &mut input {
                        row.reverse();
                    }
                }
                let boxes: Vec<_> = input.into_iter().flatten().collect();
                assert_eq!(assemble(&boxes), expected);
            }
        }
    }

    #[test]
    fn split_rows_use_the_union_height_even_with_interior_midpoints() {
        let y = 2.0_f64.powi(53);
        let boxes = [
            TextBox::new("A", Rect::new(0.0, y, 8.0, 6.8)),
            TextBox::new("B", Rect::new(9.0, y, 8.0, 6.8)),
            TextBox::new("C", Rect::new(0.0, y + 12.0, 8.0, 4.0)),
        ];
        // The first midpoint is interior, but the union rounds 6.8 to 6.
        // Only the rounded median makes the six-unit gap a paragraph.
        let rows = boxes.chunk_by(|a, b| a.rect.min_y() == b.rect.min_y());
        assert_eq!(aligned_rows(rows).as_deref(), Some("A B\n\nC"));
        assert_eq!(assemble(&boxes), "A B\n\nC");
    }

    #[test]
    fn aligned_rows_choose_column_order_per_row_and_preserve_ties() {
        let run = |s, x, y| TextBox::new(s, Rect::new(x, y, 8.0, 10.0));
        let mut rows = [
            vec![run("B", 8.0, 0.0), run("C", 8.0, 0.0), run("A", 0.0, 0.0)],
            vec![run("!", 16.0, 10.0), run("取", 8.0, 10.0), run("擷", 0.0, 10.0)],
            vec![run("　", 0.0, 20.0), run("D", 8.0, 20.0), run("E", 16.0, 20.0)],
            vec![run("G", 0.0, 40.0), run("F", -0.0, 40.0), run("H", 8.0, 40.0)],
        ];
        let expected = "A B C\n擷取!\nD E\n\nF G H";
        assert_eq!(aligned_rows(rows.iter().map(Vec::as_slice)).as_deref(), Some(expected));
        for _ in 0..2 {
            assert_eq!(assemble(&rows.concat()), expected);
            rows.reverse();
        }
    }

    #[test]
    fn aligned_rows_count_only_visible_runs_for_union_height_and_spacing() {
        let y = 2.0_f64.powi(53);
        let mut row = [
            TextBox::new("　", Rect::new(0.0, y, 8.0, 6.8)),
            TextBox::new("前", Rect::new(9.0, y, 8.0, 6.8)),
            TextBox::new("\t", Rect::new(18.0, y, 8.0, 6.8)),
            TextBox::new("", Rect::new(27.0, y, 8.0, 6.8)),
        ];
        let last = [TextBox::new("C", Rect::new(0.0, y + 12.0, 8.0, 4.0))];
        // One visible run keeps height 6.8. Two round to 6 and turn the gap into a paragraph.
        for (word, expected) in [("", "前\nC"), ("後", "前後\n\nC")] {
            row[3].text = word.into();
            let rows = [row.as_slice(), last.as_slice()];
            assert_eq!(aligned_rows(rows.into_iter()).as_deref(), Some(expected));
            assert_eq!(assemble(&rows.concat()), expected);
        }
        row[1].text.clear();
        row[3].text.clear();
        let rows = [row.as_slice(), last.as_slice()];
        assert!(aligned_rows(rows.into_iter()).is_none());
        assert_eq!(assemble(&rows.concat()), "C");
    }

    #[test]
    fn split_rows_preserve_ties_and_fall_back_on_late_exceptions() {
        let run = |s, x, y| TextBox::new(s, Rect::new(x, y, 8.0, 8.0));
        let mut boxes = [run("B", 9.0, 0.0), run("A", 0.0, 0.0), run("C", 0.0, 10.0), run("D", 0.0, 10.0)];
        // Reversing the page's columns would also reverse the tied C and D.
        assert_eq!(assemble(&boxes), "A B\nC D");
        boxes[3] = run("　", -9.0, 10.0);
        assert_eq!(assemble(&boxes), "A B\nC");
        boxes[3] = run("D", -9.0, 10.0);
        boxes[3].rect.size.height = 4.0;
        assert_eq!(assemble(&boxes), "A B\nD C");
        boxes[2] = run("C", 27.0, 4.0);
        boxes[3] = run("D", 18.0, 4.0);
        assert_eq!(assemble(&boxes), "A B D C");
    }

    #[test]
    fn assembly_matches_general_grouping_across_overlap_boundaries() {
        for top in 0..=24 {
            for height in 1..=32 {
                let mut boxes = [
                    TextBox::new("right", Rect::new(20.0, 0.0, 8.0, 10.0)),
                    TextBox::new("left", Rect::new(0.0, 0.0, 8.0, 10.0)),
                    TextBox::new("next", Rect::new(0.0, 12.0, 8.0, 10.0)),
                    TextBox::new("run", Rect::new(0.0, top as f64, 8.0, height as f64)),
                ];
                for shift in 0..boxes.len() {
                    let grouped = lines(&boxes);
                    let expected = join_lines(grouped.iter().map(|line| (&line.rect, line.boxes.iter().copied())), 0);
                    assert_eq!(assemble(&boxes), expected, "top={top} height={height} shift={shift}");
                    let mut visits = grouped.iter();
                    for_each_line(&boxes, |runs| assert_eq!(runs, visits.next().unwrap().boxes));
                    assert!(visits.next().is_none());
                    boxes.rotate_left(1);
                }
            }
        }
    }

    #[test]
    fn empty_and_blank_input() {
        assert_eq!(assemble(&[]), "");
        assert_eq!(assemble(&[tb("  ", 0.0, 0.0, 0.1)]), "");
    }

    #[test]
    fn previews_truncate() {
        assert_eq!(preview("short", 20), "short");
        assert_eq!(preview("line one\nline two\nline three", 40), "line one line two …");
        assert_eq!(preview("abcdefghijklmnopqrstuvwxyz", 10), "abcdefghi…");
        assert_eq!(preview("你好世界你好世界", 5), "你好世界…");
    }

    #[test]
    fn cjk_detection() {
        assert!(is_cjk('中') && is_cjk('の') && is_cjk('。') && is_cjk('한'));
        assert!(!is_cjk('a') && !is_cjk('1') && !is_cjk('é'));
        assert_eq!(RECOGNITION_LANGUAGES.len(), 4);
    }
    #[test]
    fn ocr_cache_is_keyed_by_base_image() {
        let mut c = OcrCache::default();
        assert!(c.get(1).is_none());
        c.store(1, std::sync::Arc::new(vec![TextBox::new("hi", Rect::new(0.0, 0.0, 10.0, 10.0))]));
        assert_eq!(c.get(1).map(|b| b.len()), Some(1));
        // Another base (the image was replaced): miss, never stale data.
        assert!(c.get(2).is_none());
        c.invalidate();
        assert!(c.get(1).is_none());
        assert!(!c.is_cached());
    }

    fn sample() -> Vec<TextBox> {
        // Pixels at scale 2: "top" at points (0,0)-(50,10), "bottom" at
        // points (0,100)-(50,110).
        vec![
            TextBox::new("top", Rect::new(0.0, 0.0, 100.0, 20.0)),
            TextBox::new("bottom", Rect::new(0.0, 200.0, 100.0, 20.0)),
        ]
    }

    fn texts(b: &[TextBox]) -> Vec<&str> {
        b.iter().map(|b| b.text.as_str()).collect()
    }

    #[test]
    fn visible_boxes_follow_the_crop() {
        let b = sample();
        assert_eq!(texts(&visible_boxes(&b, 2.0, None, &[])), ["top", "bottom"]);
        // Crop to the lower half: "top" is cut away.
        let crop = Some(Rect::new(0.0, 60.0, 200.0, 100.0));
        assert_eq!(texts(&visible_boxes(&b, 2.0, crop, &[])), ["bottom"]);
        // A box straddling the crop edge stays.
        let edge = Some(Rect::new(0.0, 5.0, 200.0, 200.0));
        assert_eq!(texts(&visible_boxes(&b, 2.0, edge, &[])), ["top", "bottom"]);
    }

    #[test]
    fn visible_boxes_drop_redacted_text() {
        let b = sample();
        // A redaction over a fifth of "top" hides the whole line.
        let hidden = [Rect::new(40.0, 0.0, 10.0, 10.0)];
        assert_eq!(texts(&visible_boxes(&b, 2.0, None, &hidden)), ["bottom"]);
        // A sliver (under 10%) does not.
        let sliver = [Rect::new(0.0, 0.0, 2.0, 10.0)];
        assert_eq!(texts(&visible_boxes(&b, 2.0, None, &sliver)), ["top", "bottom"]);
    }

    #[test]
    fn document_ocr_excludes_even_partly_hidden_runs_from_ai() {
        use crate::annotate::{Document, Shape, Style};
        use crate::geometry::Size;
        let mut doc = Document::new(Size::new(200.0, 200.0));
        // The cache holds a complete line even when one character is covered.
        doc.add(Shape::Redact { rect: Rect::new(0.0, 0.0, 2.0, 10.0), mode: Default::default() }, Style::default());
        assert_eq!(texts(&visible_in_document(&sample(), 2.0, &doc)), ["bottom"]);
        doc.undo();
        doc.set_crop(Some(Rect::new(0.0, 5.0, 200.0, 195.0)));
        assert_eq!(texts(&visible_in_document(&sample(), 2.0, &doc)), ["bottom"]);
    }

    #[test]
    fn visible_in_document_tracks_edits_and_undo() {
        use crate::annotate::{Document, Shape, Style};
        use crate::geometry::Size;
        let b = sample();
        let mut doc = Document::new(Size::new(200.0, 200.0));
        assert_eq!(visible_in_document(&b, 2.0, &doc).len(), 2);
        doc.add(Shape::Redact { rect: Rect::new(0.0, 100.0, 50.0, 10.0), mode: Default::default() }, Style::default());
        assert_eq!(texts(&visible_in_document(&b, 2.0, &doc)), ["top"]);
        assert!(doc.set_crop(Some(Rect::new(0.0, 50.0, 200.0, 150.0))));
        assert!(visible_in_document(&b, 2.0, &doc).is_empty());
        doc.undo();
        doc.undo();
        assert_eq!(visible_in_document(&b, 2.0, &doc).len(), 2);
    }
}
