//! A single, editable table from one capture. Corrections live only in
//! this preview and never replace the indexed text.
mod detect;
#[cfg(test)]
mod tests;

use super::{HistoryItem, ItemKind, Msg, OCR_TEXT_MAX_CHARS};
use crate::ocr::{self, TextBox};

/// Each cell gets a native text field. Reject oversized grids as a whole.
pub const MAX_CELLS: usize = 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Tsv,
    Markdown,
    Csv,
}

pub struct Table {
    rows: Vec<Vec<String>>,
}

impl HistoryItem {
    /// Run on a worker. Prefer indexed text, including manual corrections.
    /// Only use a second Vision pass to restore spacing when its reading
    /// order reproduces the saved text. Never undo a user's OCR edits.
    pub fn ocr_table(&self, recognize: impl FnOnce() -> Option<Vec<TextBox>>) -> Result<Table, Msg> {
        if self.kind == ItemKind::Recording {
            return Err(Msg::HistoryTableEmpty);
        }
        self.check_source()?;
        let saved = self.ocr_text.as_deref();
        if let Some(text) = saved {
            if text.trim().is_empty() {
                return Err(Msg::HistoryTableEmpty);
            }
            // At the index limit the last row may be incomplete.
            if text.chars().count() < OCR_TEXT_MAX_CHARS {
                match Table::from_text(text) {
                    Err(Msg::HistoryTableEmpty) => {}
                    result => return result,
                }
            }
        }
        let boxes = recognize();
        self.check_source()?;
        let boxes = boxes.ok_or(Msg::ToastTextFailed)?;
        let text = ocr::assemble(&boxes);
        if saved.is_some_and(|s| s != super::ocr_excerpt(&text)) {
            return Err(Msg::HistoryTableEmpty);
        }
        match Table::from_text(&text) {
            Err(Msg::HistoryTableEmpty) => Table::from_boxes(&boxes),
            result => result,
        }
    }
}

impl Table {
    pub fn rows(&self) -> &[Vec<String>] {
        &self.rows
    }

    pub fn columns(&self) -> usize {
        self.rows[0].len()
    }

    /// Row-major edits from the native grid. A missing field must never
    /// silently shift the following cells into a different column.
    pub fn correct(&mut self, values: Vec<String>) -> Result<(), Msg> {
        if values.len() != self.rows.len() * self.columns() || values.iter().all(|s| s.trim().is_empty()) {
            return Err(Msg::HistoryTableEmpty);
        }
        for (cell, value) in self.rows.iter_mut().flatten().zip(values) {
            *cell = value;
        }
        Ok(())
    }

    pub fn render(&self, format: Format) -> String {
        let mut out = String::new();
        for (r, row) in self.rows.iter().enumerate() {
            if r != 0 {
                out.push_str(if format == Format::Csv { "\r\n" } else { "\n" });
            }
            if format == Format::Markdown {
                out.push_str("| ");
            }
            for (c, cell) in row.iter().enumerate() {
                if c != 0 {
                    out.push_str(match format {
                        Format::Tsv => "\t",
                        Format::Markdown => " | ",
                        Format::Csv => ",",
                    });
                }
                append_cell(&mut out, cell, format);
            }
            if format == Format::Markdown {
                out.push_str(" |");
                if r == 0 {
                    out.push_str("\n|");
                    for _ in row {
                        out.push_str(" --- |");
                    }
                }
            }
        }
        out
    }
}

fn append_cell(out: &mut String, value: &str, format: Format) {
    let value = value.trim();
    // Spreadsheet pastes should treat OCR formulas as text, while ordinary
    // signed amounts must remain numbers.
    let formula = super::markdown::looks_like_formula(value) && value.parse::<f64>().is_err();
    if format == Format::Csv {
        return super::markdown::write_csv_field(out, value, formula);
    }
    if format == Format::Tsv && (value.starts_with('"') || formula) {
        out.push('\'');
    }
    for ch in value.chars() {
        if ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}') {
            out.push(' ');
        } else if format == Format::Markdown {
            match ch {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '\\' | '|' | '*' | '_' | '[' | ']' | '~' | '\u{60}' => {
                    out.push('\\');
                    out.push(ch);
                }
                _ => out.push(ch),
            }
        } else {
            out.push(ch);
        }
    }
}
