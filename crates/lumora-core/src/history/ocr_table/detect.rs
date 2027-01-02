//! Reduce both sources to horizontal spans in reading order. A short row
//! can then skip columns without shifting the rest of the table left.
use super::{ocr, Msg, Table, TextBox, MAX_CELLS};

struct Span {
    left: f64,
    right: f64,
    text: String,
}

type Line = Vec<Span>;

impl Table {
    /// Tabs encode explicit cells. With spaces, retain visual column
    /// positions, including indentation before a missing first value.
    pub fn from_text(text: &str) -> Result<Self, Msg> {
        // Consume CRLF as one break before splitting standalone CR and
        // Unicode breaks. An extra blank line would split the table.
        let lines = text.lines().flat_map(|s| s.split(['\r', '\u{85}', '\u{2028}', '\u{2029}'])).map(text_line);
        detect(lines, 2.0, false)
    }

    /// Use Vision's y-down rectangles in pixels or normalized coordinates.
    pub fn from_boxes(boxes: &[TextBox]) -> Result<Self, Msg> {
        let mut heights: Vec<_> = boxes.iter().filter(|b| !b.text.trim().is_empty()).map(|b| b.rect.height()).collect();
        if heights.is_empty()
            || boxes.iter().any(|b| {
                let r = b.rect;
                ![r.min_x(), r.max_x(), r.min_y(), r.max_y()].iter().all(|x| x.is_finite())
                    || r.width() <= 0.0
                    || r.height() <= 0.0
            })
        {
            return Err(Msg::HistoryTableEmpty);
        }
        // Word gaps are usually much narrower than one line of type.
        let middle = heights.len() / 2;
        let height = *heights.select_nth_unstable_by(middle, f64::total_cmp).1;
        let mut lines = Vec::new();
        let mut bottom = None;
        ocr::for_each_line(boxes, |runs| {
            let top = runs.iter().map(|b| b.rect.min_y()).fold(f64::INFINITY, f64::min);
            if bottom.is_some_and(|last| top - last > 2.0 * height) {
                lines.push(Vec::new());
            }
            bottom = Some(runs.iter().map(|b| b.rect.max_y()).fold(f64::NEG_INFINITY, f64::max));
            let mut line = Line::new();
            for b in runs {
                let left = b.rect.min_x();
                let right = b.rect.max_x();
                let text = b.text.trim();
                if let Some(prev) = line.last_mut().filter(|p| left - p.right < 0.9 * height) {
                    prev.text.push_str(ocr::joiner(&prev.text, text));
                    prev.text.push_str(text);
                    prev.right = prev.right.max(right);
                } else {
                    line.push(Span { left, right, text: text.into() });
                }
            }
            lines.push(line);
        });
        detect(lines, height * 0.75, true)
    }
}

fn text_line(line: &str) -> Line {
    if line.trim().is_empty() {
        return Vec::new();
    }
    if line.contains('\t') {
        return line
            .split('\t')
            .enumerate()
            .map(|(i, s)| {
                let left = i as f64 * 8.0;
                Span { left, right: left + 1.0, text: s.trim().into() }
            })
            .collect();
    }
    let mut cells = Line::new();
    let mut x = 0.0;
    let mut start = None;
    let mut end = 0.0;
    for (i, ch) in line.char_indices() {
        if !ch.is_whitespace() {
            if let Some((at, left)) = start {
                if x - end >= 2.0 {
                    cells.push(Span { left, right: end, text: line[at..i].trim_end().into() });
                    start = None;
                }
            }
            start.get_or_insert((i, x));
        }
        x += if ocr::is_cjk(ch) { 2.0 } else { 1.0 };
        if !ch.is_whitespace() {
            end = x;
        }
    }
    if let Some((at, left)) = start {
        cells.push(Span { left, right: end, text: line[at..].trim_end().into() });
    }
    cells
}

fn detect(lines: impl IntoIterator<Item = Line>, tolerance: f64, positioned: bool) -> Result<Table, Msg> {
    let mut block = Vec::new();
    let mut best = Err(Msg::HistoryTableEmpty);
    let mut score = 0;
    for line in lines.into_iter().chain(std::iter::once(Vec::new())) {
        if !line.is_empty() {
            block.push(line);
            continue;
        }
        // Blank lines separate tables. Ignore surrounding captions and
        // footnotes, but keep single (possibly merged) cells inside a grid.
        let mut evidence = block.iter().enumerate().filter(|(_, row)| row.len() >= 2).map(|(i, _)| i);
        if let Some(first) = evidence.next() {
            let count = evidence.clone().count() + 1;
            if count >= 2 && count > score {
                let last = evidence.next_back().unwrap();
                let candidate = align(&block, first, last, tolerance, positioned);
                if !matches!(candidate, Err(Msg::HistoryTableEmpty)) {
                    score = count;
                    best = candidate;
                }
            }
        }
        block.clear();
    }
    best
}

type Anchor = (f64, f64);

// A row can be missing any subset of columns. Seed horizontal bands with
// narrow observations first so a spanning heading cannot join two bands.
// Repeated bands establish the outer bounds of the grid.
fn cluster(lines: &[Line], tolerance: f64) -> Vec<Anchor> {
    let mut cells: Vec<_> = lines.iter().filter(|row| row.len() >= 2).flatten().collect();
    cells.sort_by(|a, b| (a.right - a.left).total_cmp(&(b.right - b.left)));
    let mut bands: Vec<(f64, f64, usize)> = Vec::new();
    for cell in cells {
        let start = bands.partition_point(|&(_, right, _)| right + tolerance < cell.left);
        let end = bands.partition_point(|&(left, _, _)| left <= cell.right + tolerance);
        if start == end {
            bands.insert(start, (cell.left, cell.right, 1));
        } else if end == start + 1 {
            let (left, right, count) = &mut bands[start];
            *left = left.min(cell.left);
            *right = right.max(cell.right);
            *count += 1;
        }
    }
    // Inside two established columns, even one distinct band is evidence
    // of a missing column. Dropping it would put its value under a different
    // heading. A lone observation outside the grid cannot extend its bounds.
    let repeated = |band: &(f64, f64, usize)| band.2 >= 2;
    let Some(first) = bands.iter().position(repeated) else { return Vec::new() };
    let last = bands.iter().rposition(repeated).unwrap();
    bands[first..=last].iter().map(|&(left, right, _)| (left, right)).collect()
}

fn complete_anchors(lines: &[Line], width: usize) -> Vec<Anchor> {
    // Wide headings can push every following column away from the body.
    // Estimate both edges from complete rows so numeric columns can align
    // on the right and merged labels can still align on the left.
    let complete: Vec<_> = lines.iter().filter(|row| row.len() == width).collect();
    let median = |col: usize, edge: fn(&Span) -> f64| {
        let mut positions: Vec<_> = complete.iter().map(|line| edge(&line[col])).collect();
        let middle = (positions.len() - 1) / 2;
        *positions.select_nth_unstable_by(middle, f64::total_cmp).1
    };
    (0..width).map(|col| (median(col, |s| s.left), median(col, |s| s.right))).collect()
}

fn align(block: &[Line], mut first: usize, mut last: usize, tolerance: f64, positioned: bool) -> Result<Table, Msg> {
    let body = &block[first..=last];
    let widest = body.iter().map(Vec::len).max().unwrap();
    if body.len() > MAX_CELLS / widest {
        return Err(Msg::HistoryTableLarge);
    }
    let mut anchors = if positioned { cluster(body, tolerance) } else { Vec::new() };
    if anchors.len() < widest {
        anchors = complete_anchors(body, widest);
    }
    let width = anchors.len();
    if positioned {
        // Keep a full-width title or total immediately adjoining the grid.
        // A short standalone caption is not evidence of another table row.
        let spans_grid = |line: &Line| {
            line.len() == 1
                && line[0].left <= anchors[0].0 + tolerance
                && line[0].right >= anchors[width - 1].1 - tolerance
        };
        if first > 0 && spans_grid(&block[first - 1]) {
            first -= 1;
        }
        if last + 1 < block.len() && spans_grid(&block[last + 1]) {
            last += 1;
        }
    }
    let lines = &block[first..=last];
    if lines.len() > MAX_CELLS / width {
        return Err(Msg::HistoryTableLarge);
    }
    let mut rows = Vec::with_capacity(lines.len());
    let mut aligned = vec![(0, 0); width];
    let mut occupied = vec![false; width];
    for line in lines {
        let mut row = vec![String::new(); width];
        let mut next = 0;
        for (i, cell) in line.iter().enumerate() {
            let last = width - (line.len() - i);
            let distance = |col: usize| {
                let (left, right) = anchors[col];
                // Keep a merged value at its left edge, even if its right
                // edge coincides with the end of a later column.
                (cell.left - left).abs().min((cell.right - right).abs() + tolerance)
            };
            // A merged box can be inset on the left and flush on the right.
            // Flatten it into the first band it overlaps. The other fields
            // stay empty and editable, just like ordinary missing values.
            let overlap = |&col: &usize| cell.left < anchors[col].1 && cell.right > anchors[col].0;
            let col = (next..=last)
                .find(|c| positioned && overlap(c))
                .unwrap_or_else(|| (next..=last).min_by(|&a, &b| distance(a).total_cmp(&distance(b))).unwrap());
            if line.len() >= 2 && col > 0 {
                let (left, right) = anchors[col];
                if (cell.left - left).abs() <= tolerance {
                    aligned[col].0 += 1;
                }
                if (cell.right - right).abs() <= tolerance {
                    aligned[col].1 += 1;
                }
            }
            occupied[col] |= !cell.text.is_empty();
            row[col].clone_from(&cell.text);
            next = col + 1;
        }
        rows.push(row);
    }
    let repeated = aligned.iter().any(|&(left, right)| left >= 2 || right >= 2);
    if !repeated || occupied.into_iter().filter(|filled| *filled).count() < 2 {
        return Err(Msg::HistoryTableEmpty);
    }
    Ok(Table { rows })
}
