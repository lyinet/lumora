//! Single-capture review. Keep the frozen source and its results together,
//! so a later change of selection cannot redirect a note.
mod blocks;
#[cfg(test)]
mod tests;

use super::{indexed_text, scan, Confirmed, HashSet, HistoryItem, Kind, Msg, MAX_ENTITIES};
use crate::history::OCR_TEXT_MAX_CHARS;
use crate::i18n::Language;

pub struct Workbench {
    source: HistoryItem,
    rows: Vec<(Kind, String)>,
}

impl Workbench {
    pub fn new(source: HistoryItem) -> Result<Self, Msg> {
        let rows = extract(indexed_text(&source).ok_or(Msg::WorkbenchEmpty)?)?;
        Ok(Self { source, rows })
    }

    pub fn source(&self) -> &HistoryItem {
        &self.source
    }

    pub fn rows(&self) -> &[(Kind, String)] {
        &self.rows
    }

    /// Copy values verbatim, without category labels or OCR autocorrection.
    pub fn copy_text(&self, row: Option<usize>) -> Option<String> {
        match row {
            Some(i) => self.rows.get(i).map(|(_, value)| value.clone()),
            None => Some(self.rows.iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>().join("\n")),
        }
    }

    /// Keep headings in the note, even when the original text mixed several
    /// kinds on the same line. Commit this as one idempotent append.
    pub fn into_note(self, language: Language) -> Confirmed {
        let mut note = String::new();
        let mut previous = None;
        for (kind, value) in self.rows {
            if previous != Some(kind) {
                if previous.is_some() {
                    note.push_str("\n\n");
                }
                note.push_str(kind.label().text(language));
            } else if kind == Kind::Code {
                note.push('\n');
            }
            previous = Some(kind);
            note.push('\n');
            note.push_str(&value);
        }
        Confirmed(vec![(self.source, vec![note])])
    }
}

/// Pure recognition. A code block is opaque (e.g. shell $1 isn't money).
/// Table cells can also contain useful dates, addresses and amounts.
fn extract(text: &str) -> Result<Vec<(Kind, String)>, Msg> {
    if text.chars().count() > OCR_TEXT_MAX_CHARS {
        return Err(Msg::WorkbenchLarge);
    }
    let lines: Vec<_> = text.lines().flat_map(|s| s.split(['\r', '\u{85}', '\u{2028}', '\u{2029}'])).collect();
    let mut rest = lines.as_slice();
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    let mut previous = None;
    while let Some((&line, tail)) = rest.split_first() {
        if let Some((body, consumed)) = blocks::code(rest) {
            if !body.trim().is_empty() {
                rows.push((Kind::Code, body));
            }
            rest = &rest[consumed..];
            previous = None;
        } else {
            let line = line.trim();
            let style = blocks::columns(line);
            let table =
                style.is_some() && (style == previous || tail.first().and_then(|s| blocks::columns(s.trim())) == style);
            if table && !blocks::divider(line) {
                rows.push((Kind::TableRow, line.to_owned()));
            }
            // Bound URLs and currencies by the detected column separator.
            // Outside a table, a comma can belong to a URL or a price.
            for cell in line.split(|c| {
                table
                    && match style {
                        Some(blocks::Columns::Pipes) => matches!(c, '|' | '｜'),
                        Some(blocks::Columns::Commas(_)) => matches!(c, ',' | '，'),
                        _ => false,
                    }
            }) {
                for (kind, value) in scan::entities(cell) {
                    if seen.insert((kind, value)) {
                        rows.push((kind, value.to_owned()));
                    }
                }
            }
            previous = style;
            rest = tail;
        }
        if rows.len() > MAX_ENTITIES {
            return Err(Msg::WorkbenchLarge);
        }
    }
    if rows.is_empty() {
        return Err(Msg::WorkbenchNoMatches);
    }
    // Stable sort keeps the reading order within each group, including
    // repeated table rows which may represent separate transactions.
    rows.sort_by_key(|(kind, _)| *kind);
    Ok(rows)
}
