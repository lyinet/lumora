//! History clipboard lists and Markdown, CSV and JSON file exports.

use std::collections::HashSet;
use std::fmt::Write;
use std::path::PathBuf;

use super::{browse::indexed_text, Filter, HistoryItem, HistoryOverview, HistorySearch, ItemKind, SourceFile};
use crate::format::format_utc;
use crate::i18n::{format_args_into, Language, Msg};

mod notes;
pub use notes::{NotePreview, TaggedNotes};

/// A nonempty snapshot of the checked file names. No directories, tags,
/// source metadata or OCR text need to travel with the clipboard request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FavoriteList {
    favorites: Vec<String>,
    others: Vec<String>,
}

/// Distinct checked rows frozen before a copy or save dialog can be
/// overtaken by a different sort, selection or library revision.
#[derive(Clone, PartialEq, Eq)]
pub struct CheckedOcr(pub(super) Vec<HistoryItem>);

impl std::fmt::Debug for CheckedOcr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckedOcr").field("count", &self.0.len()).finish_non_exhaustive()
    }
}

impl CheckedOcr {
    pub fn copy(&self) -> Option<OcrMarkdown> {
        render(self.0.iter(), Destination::Clipboard)
    }

    pub fn export(&self, lang: Language) -> Option<OcrMarkdown> {
        render(self.0.iter(), Destination::File(lang))
    }
}

/// All hits at click time, independent of the selection and loaded pages.
#[derive(Clone, PartialEq, Eq)]
pub struct FilteredOcrList {
    rows: Vec<OcrRow>,
    empty_library: bool,
}

/// Checked hits at click time, including their visible tags and stars.
#[derive(Clone, PartialEq, Eq)]
pub struct SelectedOcrList {
    rows: Vec<SelectedOcrRow>,
    no_matches: bool,
}

/// Checked paths in display order, without OCR text or other capture metadata.
#[derive(Clone, PartialEq, Eq)]
pub struct SelectedPaths {
    paths: Vec<PathBuf>,
    no_matches: bool,
}

// UI events are debug-logged. Keep paths and recognized text out of logs.
impl std::fmt::Debug for SelectedPaths {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SelectedPaths").field("count", &self.item_count()).finish_non_exhaustive()
    }
}

impl std::fmt::Debug for FilteredOcrList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FilteredOcrList").field("count", &self.rows.len()).finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
struct OcrRow {
    path: PathBuf,
    created_at: u64,
    file_identity: Option<SourceFile>,
    text: Option<String>,
}

impl OcrRow {
    fn new(item: &HistoryItem) -> Self {
        Self {
            path: item.path.clone(),
            created_at: item.created_at,
            file_identity: item.file_identity,
            text: indexed_text(item).map(str::to_owned),
        }
    }

    fn file_name(&self) -> std::borrow::Cow<'_, str> {
        self.path.file_name().unwrap_or_default().to_string_lossy()
    }

    fn created_at_utc(&self) -> String {
        format_utc(self.created_at).replacen(' ', "T", 1)
    }

    fn heading(&self, out: &mut String, date: &str) {
        write!(out, "## {date} · ").unwrap();
        inline(out, &self.file_name());
        out.push_str("\n\n");
    }

    fn current_text(&self) -> Option<&str> {
        self.text.as_deref().filter(|_| self.file_identity == SourceFile::of(&self.path))
    }
}

#[derive(Clone, PartialEq, Eq)]
struct SelectedOcrRow {
    capture: OcrRow,
    recording: bool,
    favorite: bool,
    tags: Vec<String>,
}

impl std::fmt::Debug for SelectedOcrList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SelectedOcrList").field("count", &self.item_count()).finish_non_exhaustive()
    }
}

impl HistorySearch {
    /// Keep the fields needed for rendering and rechecking file identity.
    pub fn filtered_ocr_list(&self) -> FilteredOcrList {
        FilteredOcrList { rows: self.iter().map(OcrRow::new).collect(), empty_library: !self.has_items() }
    }

    pub fn selected_ocr_list(&self) -> SelectedOcrList {
        SelectedOcrList {
            no_matches: self.is_empty(),
            rows: self
                .checked_items()
                .map(|item| SelectedOcrRow {
                    capture: OcrRow::new(item),
                    recording: item.kind == ItemKind::Recording,
                    favorite: item.favorite,
                    tags: item.tags.iter().cloned().collect(),
                })
                .collect(),
        }
    }

    /// Walk the filtered results, including pages not yet drawn. A path is
    /// counted once, but distinct captures with the same name both belong.
    pub fn checked_items(&self) -> impl Iterator<Item = &HistoryItem> {
        checked(self.iter(), self.selected())
    }

    pub fn selected_path_list(&self) -> SelectedPaths {
        SelectedPaths {
            paths: self.checked_items().map(|item| item.path.clone()).collect(),
            no_matches: self.is_empty(),
        }
    }

    pub fn checked_ocr(&self) -> Option<CheckedOcr> {
        self.ocr_selection()?;
        Some(CheckedOcr(self.checked_items().cloned().collect()))
    }

    pub fn favorite_list(&self) -> Option<FavoriteList> {
        let mut list = FavoriteList { favorites: Vec::new(), others: Vec::new() };
        for item in self.checked_items() {
            let group = if item.favorite { &mut list.favorites } else { &mut list.others };
            group.push(item.file_name());
        }
        (!list.favorites.is_empty() || !list.others.is_empty()).then_some(list)
    }
}

impl FilteredOcrList {
    /// Preserve each indexed text verbatim, without headings or placeholders.
    /// Check file identities on the worker before touching the pasteboard.
    pub fn plain_text(&self) -> Result<String, Msg> {
        if self.rows.is_empty() {
            return Err(if self.empty_library { Msg::HistoryOverviewNoLibrary } else { Msg::HistoryOverviewCopyNone });
        }
        let mut out = String::new();
        for text in self.rows.iter().filter_map(OcrRow::current_text) {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(text);
        }
        (!out.is_empty()).then_some(out).ok_or(Msg::HistoryFilteredOcrEmpty)
    }

    /// Run on the worker queue. Never offer an empty or placeholder-only
    /// document to the clipboard, even if a file changed after the click.
    pub fn markdown(&self, lang: Language, local_date: impl Fn(u64) -> String) -> Result<String, Msg> {
        if self.rows.is_empty() {
            return Err(Msg::HistoryOverviewCopyNone);
        }
        let mut out = String::new();
        let mut has_text = false;
        for row in &self.rows {
            row.heading(&mut out, &local_date(row.created_at));
            if let Some(text) = row.current_text() {
                has_text = true;
                ocr_block(&mut out, text);
            } else {
                writeln!(out, "{}\n", Msg::HistoryFilteredOcrMissing.text(lang)).unwrap();
            }
        }
        has_text.then_some(out).ok_or(Msg::HistoryFilteredOcrEmpty)
    }
}

impl SelectedPaths {
    pub fn item_count(&self) -> usize {
        self.paths.len()
    }

    /// One physical line per stored path. Escape the escape character too,
    /// so a literal "\n" in a file name stays distinct from a line feed.
    pub fn text(&self) -> Result<String, Msg> {
        if self.paths.is_empty() {
            return Err(if self.no_matches {
                Msg::HistorySelectedPathsNoMatches
            } else {
                Msg::HistorySelectedPathsNone
            });
        }
        let mut out = String::new();
        for (i, path) in self.paths.iter().enumerate() {
            // Lossy conversion could silently identify a different file.
            let path = path.to_str().filter(|s| !s.is_empty()).ok_or(Msg::TextCopyFailed)?;
            if i > 0 {
                out.push('\n');
            }
            for ch in path.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if inline_control(c) => write!(out, "\\u{:04x}", c as u32).unwrap(),
                    _ => out.push(ch),
                }
            }
        }
        Ok(out)
    }
}

impl SelectedOcrList {
    /// Distinguish a filter with no hits from a list with no checkmarks.
    pub fn no_matches(&self) -> bool {
        self.no_matches
    }

    /// Count the distinct checked paths in this snapshot, including rows without text.
    pub fn item_count(&self) -> usize {
        self.rows.len()
    }

    /// Keep the shared clipboard and file schema independent of the UI language and the index.
    pub fn json(&self) -> Result<String, Msg> {
        #[derive(serde::Serialize)]
        struct Entry<'a> {
            file_name: std::borrow::Cow<'a, str>,
            created_at_utc: String,
            tags: &'a [String],
            favorite: bool,
            ocr_summary: Option<String>,
        }

        if self.rows.is_empty() {
            return Err(Msg::HistorySelectedJsonNone);
        }
        let entries: Vec<_> = self
            .rows
            .iter()
            .map(|row| Entry {
                file_name: row.capture.file_name(),
                created_at_utc: row.capture.created_at_utc(),
                tags: &row.tags,
                favorite: row.favorite,
                ocr_summary: row.capture.current_text().map(ocr_summary),
            })
            .collect();
        serde_json::to_string_pretty(&entries).map_err(|_| Msg::TextCopyFailed)
    }

    /// Keep one physical line per checked path, including captures with no usable text.
    pub fn tsv(&self) -> Result<String, Msg> {
        if self.rows.is_empty() {
            return Err(if self.no_matches { Msg::HistorySelectedTsvNoMatches } else { Msg::HistorySelectedTsvNone });
        }
        let mut out = String::from("file_name\tcreated_at_utc\ttags\tfavorite\tocr_text");
        for row in &self.rows {
            out.push('\n');
            tsv_field(&mut out, row.capture.file_name())?;
            write!(out, "\t{}\t", row.capture.created_at_utc()).unwrap();
            tsv_field(&mut out, &row.tags)?;
            write!(out, "\t{}\t", row.favorite).unwrap();
            if let Some(text) = row.capture.current_text() {
                tsv_field(&mut out, text)?;
            }
        }
        Ok(out)
    }

    /// Same columns as TSV. Separate CSV records with CRLF and preserve
    /// literal line breaks inside quoted cells.
    pub fn csv(&self) -> Result<String, Msg> {
        if self.rows.is_empty() {
            return Err(if self.no_matches { Msg::HistorySelectedCsvNoMatches } else { Msg::HistorySelectedCsvNone });
        }
        let mut out = String::from("file_name,created_at_utc,tags,favorite,ocr_text");
        for row in &self.rows {
            out.push_str("\r\n");
            csv_field(&mut out, &row.capture.file_name());
            write!(out, ",{},", row.capture.created_at_utc()).unwrap();
            let tags = serde_json::to_string(&row.tags).map_err(|_| Msg::TextCopyFailed)?;
            csv_field(&mut out, &tags);
            write!(out, ",{},", row.favorite).unwrap();
            if let Some(text) = row.capture.current_text() {
                csv_field(&mut out, text);
            }
        }
        Ok(out)
    }

    /// Render every checked row on the worker queue, even if all need placeholders.
    pub fn markdown(&self, lang: Language) -> Result<String, Msg> {
        if self.rows.is_empty() {
            return Err(Msg::HistorySelectedOcrNone);
        }
        let mut out = String::new();
        for row in &self.rows {
            row.capture.heading(&mut out, &format_utc(row.capture.created_at));
            let star = if row.favorite { Msg::HistoryOcrFavorite } else { Msg::HistoryOcrNotFavorite };
            write!(out, "{} · ", star.text(lang)).unwrap();
            if row.tags.is_empty() {
                out.push_str(Msg::HistoryUntagged.text(lang));
            } else {
                out.push_str(Msg::HistoryOcrTags.text(lang));
                for tag in &row.tags {
                    out.push(' ');
                    code_span(&mut out, tag);
                }
            }
            out.push_str("\n\n");
            if let Some(text) = row.capture.current_text() {
                ocr_block(&mut out, text);
            } else {
                let missing = if row.recording { Msg::HistoryOcrRecording } else { Msg::HistoryFilteredOcrMissing };
                writeln!(out, "{}\n", missing.text(lang)).unwrap();
            }
        }
        Ok(out)
    }
}

/// Keep tag arrays intact. For plain text use just the JSON string contents,
/// so leading quotes cannot start a quoted cell and literal "\n" stays distinct from LF.
fn tsv_field(out: &mut String, value: impl serde::Serialize) -> Result<(), Msg> {
    let json = serde_json::to_string(&value).map_err(|_| Msg::TextCopyFailed)?;
    let field = json.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(&json);
    for ch in field.chars() {
        match ch {
            // These line breaks are valid unescaped JSON characters.
            '\u{85}' | '\u{2028}' | '\u{2029}' => write!(out, "\\u{:04x}", ch as u32).unwrap(),
            _ => out.push(ch),
        }
    }
    Ok(())
}

pub(super) fn looks_like_formula(value: &str) -> bool {
    let significant =
        value.trim_start_matches(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '\u{feff}' | '\u{200b}'));
    significant.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
}

/// Quoting protects cell boundaries, but spreadsheets can still evaluate the
/// decoded value. Put the text marker inside the quotes, before any whitespace.
fn csv_field(out: &mut String, value: &str) {
    write_csv_field(out, value, looks_like_formula(value) || value.starts_with(['\t', '\r', '\n']));
}

pub(super) fn write_csv_field(out: &mut String, value: &str, mark_as_text: bool) {
    let quoted = value.contains([',', '"', '\r', '\n', '\t', '\u{85}', '\u{2028}', '\u{2029}']);
    if quoted {
        out.push('"');
    }
    if mark_as_text {
        out.push('\'');
    }
    for part in value.split_inclusive('"') {
        out.push_str(part);
        if part.ends_with('"') {
            out.push('"');
        }
    }
    if quoted {
        out.push('"');
    }
}

/// A single line of at most 160 Unicode scalar values, including the ellipsis.
fn ocr_summary(text: &str) -> String {
    const LIMIT: usize = 160;
    let mut space = false;
    let mut chars = text.trim().chars().filter_map(|ch| {
        if ch.is_whitespace() {
            let repeated = space;
            space = true;
            (!repeated).then_some(' ')
        } else {
            space = false;
            Some(ch)
        }
    });
    let mut summary: String = chars.by_ref().take(LIMIT).collect();
    if chars.next().is_some() {
        summary.pop();
        summary.push('…');
    }
    summary
}

impl FavoriteList {
    pub fn summary(&self, lang: Language) -> String {
        let (favorites, others) = (self.favorites.len(), self.others.len());
        format_args_into(Msg::HistoryListSummary.text(lang), &[&(favorites + others), &favorites, &others])
    }

    pub fn markdown(&self, lang: Language) -> String {
        let mut out = String::new();
        for (title, names) in [(Msg::HistoryListFavorites, &self.favorites), (Msg::HistoryListOthers, &self.others)] {
            if names.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            writeln!(out, "## {}\n", format_args_into(title.text(lang), &[&names.len()])).unwrap();
            for name in names {
                out.push_str("- ");
                code_span(&mut out, name);
                out.push('\n');
            }
        }
        out
    }
}

impl HistoryOverview {
    /// Render only the two scopes and five counts. It contains no paths or
    /// record data, so copying it cannot expose more than the visible totals.
    pub fn markdown(self, lang: Language) -> String {
        let title = Msg::HistoryOverviewTitle.text(lang);
        let metric = Msg::HistoryOverviewMetric.text(lang);
        let library = Msg::HistoryOverviewLibrary.text(lang);
        let filtered = Msg::HistoryOverviewFiltered.text(lang);
        let mut out = format!("# {title}\n\n| {metric} | {library} | {filtered} |\n| --- | ---: | ---: |\n");
        let (all, current) = (self.library, self.filtered);
        for (label, total, matches) in [
            (Msg::HistoryOverviewTotal, all.total, current.total),
            (Msg::HistoryOverviewFavorites, all.favorites, current.favorites),
            (Msg::HistoryOverviewOcr, all.ocr_text, current.ocr_text),
            (Msg::HistoryOverviewTags, all.tag_kinds, current.tag_kinds),
            (Msg::HistoryOverviewRecent7, all.last_7_days, current.last_7_days),
        ] {
            writeln!(out, "| {} | {total} | {matches} |", label.text(lang)).unwrap();
        }
        out
    }

    pub fn summary(self, lang: Language) -> String {
        format_args_into(Msg::HistoryOverviewSummary.text(lang), &[&self.library.total, &self.filtered.total])
    }
}

fn backtick_fence(text: &str, minimum: usize) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat(minimum.max(longest + 1))
}

// Literal code spans keep names and tags inert. CommonMark strips one
// matching pair of padding spaces.
fn code_span(out: &mut String, value: &str) {
    let value = value.replace(inline_control, " ");
    let fence = backtick_fence(&value, 1);
    let pad = if value.starts_with(['`', ' ']) || value.ends_with(['`', ' ']) { " " } else { "" };
    write!(out, "{fence}{pad}{value}{pad}{fence}").unwrap();
}

fn ocr_block(out: &mut String, text: &str) {
    // A fence longer than any run in the OCR keeps even pasted
    // Markdown, HTML and closing fences literal, including indentation.
    let fence = backtick_fence(text, 3);
    writeln!(out, "{fence}text").unwrap();
    out.push_str(text);
    if !text.ends_with('\n') {
        out.push('\n');
    }
    writeln!(out, "{fence}\n").unwrap();
}

#[derive(Debug, PartialEq, Eq)]
pub struct OcrMarkdown {
    pub markdown: String,
    pub exported: usize,
    pub skipped: usize,
}

impl OcrMarkdown {
    pub fn summary(&self, lang: Language) -> String {
        format_args_into(Msg::HistoryOcrSummary.text(lang), &[&self.exported, &self.skipped])
    }
}

/// Keep the original string API for callers that only need the document.
pub fn ocr_markdown(items: &[HistoryItem], selected: &HashSet<PathBuf>, lang: Language) -> Option<String> {
    ocr_markdown_export(items, selected, lang).map(|result| result.markdown)
}

/// Clipboard text contains only screenshot headings and literal OCR. An empty
/// report still carries the skipped count and must not replace the clipboard.
pub fn ocr_markdown_copy(items: &[HistoryItem], selected: &HashSet<PathBuf>) -> Option<OcrMarkdown> {
    render(checked(items.iter(), selected), Destination::Clipboard)
}

pub fn ocr_markdown_export(items: &[HistoryItem], selected: &HashSet<PathBuf>, lang: Language) -> Option<OcrMarkdown> {
    render(checked(items.iter(), selected), Destination::File(lang))
}

enum Destination {
    Clipboard,
    File(Language),
}

fn checked<'a>(
    items: impl Iterator<Item = &'a HistoryItem>,
    selected: &'a HashSet<PathBuf>,
) -> impl Iterator<Item = &'a HistoryItem> {
    let mut remaining: HashSet<_> = selected.iter().collect();
    items.filter(move |item| remaining.remove(&item.path)).take(selected.len())
}

/// Check the snapshot's window and OCR against the same file on the worker queue.
fn render<'a>(items: impl Iterator<Item = &'a HistoryItem>, destination: Destination) -> Option<OcrMarkdown> {
    let mut out = match destination {
        Destination::Clipboard => String::new(),
        Destination::File(lang) => format!("# {}\n\n", Msg::HistoryOcrMarkdownTitle.text(lang)),
    };
    let (mut exported, mut skipped) = (0, 0);
    for item in items {
        let file = item.file_on_disk();
        let text = item.ocr_text.as_deref().filter(|text| item.file_identity == file && !text.trim().is_empty());
        if matches!(destination, Destination::Clipboard) && (!Filter::Screenshots.accepts(item) || text.is_none()) {
            skipped += 1;
            continue;
        }
        out.push_str("## ");
        inline(&mut out, &item.file_name_lossy());
        out.push_str("\n\n");
        if let Destination::File(lang) = destination {
            metadata(&mut out, item, file, lang);
        }
        if let Some(text) = text {
            exported += 1;
            ocr_block(&mut out, text);
        } else if let Destination::File(lang) = destination {
            skipped += 1;
            writeln!(out, "{}\n", Msg::HistoryOcrMarkdownMissing.text(lang)).unwrap();
        }
    }
    if exported + skipped == 0 {
        return None;
    }
    let mut result = OcrMarkdown { markdown: out, exported, skipped };
    if let Destination::File(lang) = destination {
        let summary = result.summary(lang);
        writeln!(result.markdown, "---\n\n{summary}").unwrap();
    }
    Some(result)
}

fn metadata(out: &mut String, item: &HistoryItem, file: Option<SourceFile>, lang: Language) {
    writeln!(out, "- **{}** {}", Msg::HistoryOcrCaptured.text(lang), format_utc(item.created_at)).unwrap();
    if let Some(source) = item.current_source(file) {
        for (label, value) in [(Msg::HistoryOcrSourceApp, &source.app), (Msg::HistoryOcrWindow, &source.window_title)] {
            if !value.trim().is_empty() {
                write!(out, "- **{}** ", label.text(lang)).unwrap();
                inline(out, value.trim());
                out.push('\n');
            }
        }
    }
    out.push('\n');
}

fn inline_control(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// Keep file names and window metadata on a single line and out of
/// Markdown links, emphasis, table markup and inline HTML.
fn inline(out: &mut String, value: &str) {
    for c in value.chars() {
        match c {
            c if inline_control(c) => out.push(' '),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '#' | '|' | '~' | '!' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{CaptureSource, FileMeta, HistoryDay, HistoryIndex, HistoryStats};
    use std::rc::Rc;

    fn shot(name: &str, text: Option<&str>) -> HistoryItem {
        let mut row = HistoryItem::new(
            PathBuf::from("virtual").join(name),
            ItemKind::Screenshot,
            FileMeta { created: 951_782_400, ..Default::default() },
        );
        row.ocr_text = text.map(str::to_owned);
        row
    }

    #[test]
    fn favorite_list_freezes_checked_names_in_display_order_within_groups() {
        let mut movie = shot("z.mov", None);
        movie.kind = ItemKind::Recording;
        let mut star = shot("z.png", Some("private body"));
        star.source = CaptureSource::from_window("Notes".into(), "Draft".into());
        star.tags.insert("private tag".into());
        star.favorite = true;
        let mut doc = shot("a.lumora", None);
        doc.kind = ItemKind::Document;
        doc.favorite = true;
        let rows = Rc::new(vec![movie, star, shot("unchecked.png", None), shot("a.png", None), doc]);
        let mut search = HistorySearch::new(rows.clone(), Filter::All, "");
        assert!(search.favorite_list().is_none());
        for i in [4, 3, 1, 0] {
            search.set_selected(i, true);
        }
        let checked = search.selected().clone();
        let list = search.favorite_list().unwrap();
        assert_eq!(search.selected(), &checked);
        assert_eq!(rows.iter().map(|r| r.favorite).collect::<Vec<_>>(), [false, true, false, false, true]);
        search.set_query("unchecked");
        assert!(search.favorite_list().is_none());
        assert_eq!(
            list.markdown(Language::En),
            "## Favorites (2)\n\n- `z.png`\n- `a.lumora`\n\n## Not in Favorites (2)\n\n- `z.mov`\n- `a.png`\n"
        );
        assert_eq!(list.summary(Language::En), "4 total · 2 in Favorites · 2 not in Favorites");
    }

    #[test]
    fn overview_markdown_contains_both_scopes_and_all_translated_metrics() {
        let overview = HistoryOverview {
            library: HistoryStats { total: 12, favorites: 7, ocr_text: 8, tag_kinds: 6, last_7_days: 9 },
            filtered: HistoryStats { total: 5, favorites: 2, ocr_text: 3, tag_kinds: 4, last_7_days: 1 },
        };
        for (lang, table, summary) in [
            (
                Language::En,
                concat!(
                    "# Capture History Summary\n\n| Metric | Before filtering | Current filter |\n| --- | ---: | ---: |\n",
                    "| Total | 12 | 5 |\n| Favorites | 7 | 2 |\n| OCR text | 8 | 3 |\n",
                    "| Distinct tags | 6 | 4 |\n| Last 7 days (local calendar) | 9 | 1 |\n",
                ),
                "12 before filtering · 5 in the current filter",
            ),
            (
                Language::ZhHans,
                concat!(
                    "# 截图历史概览\n\n| 指标 | 筛选前 | 当前筛选 |\n| --- | ---: | ---: |\n",
                    "| 总数 | 12 | 5 |\n| 收藏数 | 7 | 2 |\n| 有 OCR 文本 | 8 | 3 |\n",
                    "| 标签种类 | 6 | 4 |\n| 最近 7 天（本地日历） | 9 | 1 |\n",
                ),
                "筛选前 12 项 · 当前筛选 5 项",
            ),
            (
                Language::ZhHant,
                concat!(
                    "# 截圖歷史概覽\n\n| 指標 | 篩選前 | 目前篩選 |\n| --- | ---: | ---: |\n",
                    "| 總數 | 12 | 5 |\n| 最愛數 | 7 | 2 |\n| 有 OCR 文字 | 8 | 3 |\n",
                    "| 標籤種類 | 6 | 4 |\n| 最近 7 天（本地日曆） | 9 | 1 |\n",
                ),
                "篩選前 12 項 · 目前篩選 5 項",
            ),
        ] {
            assert_eq!(overview.markdown(lang), table);
            assert_eq!(overview.summary(lang), summary);
        }
    }

    #[test]
    fn overview_copy_uses_all_hits_and_omits_record_details() {
        let mut rows: Vec<_> = (0..245).map(|i| shot(&format!("match-{i}.png"), None)).collect();
        rows[244].tags.insert("virtual-tag".into());
        rows[244].ocr_text = Some("virtual-text".into());
        rows.push(shot("other.png", None));
        let mut search = HistorySearch::new(Rc::new(rows), Filter::All, "match");
        let overview = search.overview(951_782_400, |t| HistoryDay::fixed_offset(t, 0));
        assert!(overview.can_copy());
        assert!(search.selected().is_empty());
        search.set_query("missing");
        assert!(!search.overview(951_782_400, |t| HistoryDay::fixed_offset(t, 0)).can_copy());
        for lang in Language::ALL {
            let markdown = overview.markdown(lang);
            assert!(markdown.contains(&format!("| {} | 246 | 245 |", Msg::HistoryOverviewTotal.text(lang))));
            assert!(markdown.contains(&format!("| {} | 1 | 1 |", Msg::HistoryOverviewOcr.text(lang))));
            assert!(markdown.contains(&format!("| {} | 1 | 1 |", Msg::HistoryOverviewTags.text(lang))));
            assert!(!markdown.contains("virtual") && !markdown.contains(".png"));
        }
    }

    #[test]
    fn favorite_list_deduplicates_paths_and_keeps_unusual_names_on_one_literal_line() {
        let first = shot("one/same.png", None);
        let mut duplicate = first.clone();
        duplicate.favorite = true;
        let rows =
            Rc::new(vec![first, duplicate, shot("two/same.png", None), shot("`a``[x](y)\n## <b>\u{2028}_.png", None)]);
        let mut search = HistorySearch::new(rows, Filter::All, "");
        search.set_all_selected(true);
        let list = search.favorite_list().unwrap();
        assert_eq!(
            list.markdown(Language::En),
            "## Not in Favorites (3)\n\n- `same.png`\n- `same.png`\n- ``` `a``[x](y) ## <b> _.png ```\n"
        );
        assert_eq!(list.summary(Language::ZhHans), "共 3 项 · 已收藏 0 项 · 未收藏 3 项");
        assert_eq!(list.summary(Language::ZhHant), "共 3 項 · 已加入最愛 0 項 · 未加入最愛 3 項");
    }

    #[test]
    fn favorite_list_respects_filters_across_pages_and_omits_empty_groups() {
        let mut rows: Vec<_> = (0..245).map(|i| shot(&format!("match-{i}.png"), None)).collect();
        for (i, row) in rows.iter_mut().enumerate() {
            row.favorite = i % 2 == 0;
        }
        let mut hidden = shot("hidden.png", None);
        hidden.favorite = true;
        rows.push(hidden);
        let mut search = HistorySearch::new(Rc::new(rows), Filter::All, "match");
        search.set_all_selected(true);
        let list = search.favorite_list().unwrap();
        assert_eq!(list.summary(Language::En), "245 total · 123 in Favorites · 122 not in Favorites");
        // Changing this filter clears the old selection; select the filtered results anew.
        search.set_favorites_only(true);
        assert!(search.favorite_list().is_none());
        search.set_all_selected(true);
        let stars = search.favorite_list().unwrap();
        for (lang, heading) in [
            (Language::En, "## Favorites (123)"),
            (Language::ZhHans, "## 已收藏（123）"),
            (Language::ZhHant, "## 已加入最愛（123）"),
        ] {
            let expected: String = (0..245).step_by(2).map(|i| format!("- `match-{i}.png`\n")).collect();
            assert_eq!(stars.markdown(lang), format!("{heading}\n\n{expected}"));
        }
        search.set_all_selected(false);
        assert!(search.favorite_list().is_none());
    }

    #[test]
    fn selected_paths_keep_full_names_and_escape_line_breaks_without_ambiguity() {
        let names = [
            "/virtual/目录 with spaces/\"a,b\"\n.png",
            r#"/virtual/目录 with spaces/"a,b"\n.png"#,
            "/virtual/\r\n\t\0\u{b}\u{c}\u{1b}\u{7f}\u{85}\u{2028}\u{2029}.png",
        ];
        let rows = names.map(|name| shot(name, Some("private text")));
        let mut search = HistorySearch::new(Rc::new(rows.into()), Filter::All, "");
        search.set_all_selected(true);
        let list = search.selected_path_list();
        assert_eq!(format!("{list:?}"), "SelectedPaths { count: 3, .. }");
        assert_eq!(
            list.text().unwrap(),
            [
                r#"/virtual/目录 with spaces/"a,b"\n.png"#,
                r#"/virtual/目录 with spaces/"a,b"\\n.png"#,
                r"/virtual/\r\n\t\u0000\u000b\u000c\u001b\u007f\u0085\u2028\u2029.png",
            ]
            .join("\n")
        );
    }

    #[test]
    fn selected_paths_freeze_checked_hits_once_per_path_and_distinguish_empty_states() {
        let mut movie = shot("other/clip.mov", None);
        movie.kind = ItemKind::Recording;
        let rows = Rc::new(vec![
            shot("first/clip.mov", Some("one")),
            shot("unchecked.png", None),
            shot("first/clip.mov", Some("two")),
            movie,
        ]);
        let mut search = HistorySearch::new(rows, Filter::All, "");
        let unchecked = search.selected_path_list();
        search.set_selected(3, true);
        search.set_selected(0, true);
        let checked = search.selected_path_list();
        search.set_query("absent");
        assert_eq!(search.selected_path_list().text(), Err(Msg::HistorySelectedPathsNoMatches));
        assert_eq!(unchecked.text(), Err(Msg::HistorySelectedPathsNone));
        assert_eq!(checked.item_count(), 2);
        assert_eq!(checked.text().unwrap(), "virtual/first/clip.mov\nvirtual/other/clip.mov");
    }

    #[cfg(unix)]
    #[test]
    fn selected_paths_never_substitute_or_copy_a_partial_invalid_path_list() {
        use std::os::unix::ffi::OsStringExt;
        let mut invalid = shot("invalid.png", None);
        invalid.path = std::ffi::OsString::from_vec(b"virtual/\xff.png".to_vec()).into();
        let rows = Rc::new(vec![shot("valid.png", None), invalid]);
        let mut search = HistorySearch::new(rows, Filter::All, "");
        search.set_all_selected(true);
        assert_eq!(search.selected_path_list().text(), Err(Msg::TextCopyFailed));
    }

    #[test]
    fn selected_ocr_freezes_checked_rows_in_display_order_without_grouping_or_logging_contents() {
        let mut first = shot("folder/[z].png", Some("  hello\n```\n## example"));
        first.tags.extend(["zeta".into(), "alpha".into(), "`tag`".into()]);
        first.source = CaptureSource::from_window("Private App".into(), "Private Window".into());
        let mut last = shot("a.lumora", Some("document"));
        last.kind = ItemKind::Document;
        last.favorite = true;
        last.created_at -= 1;
        let rows = Rc::new(vec![first, shot("unchecked.png", Some("omit me")), last]);
        let mut search = HistorySearch::new(rows, Filter::All, "");
        assert_eq!(search.selected_ocr_list().markdown(Language::En), Err(Msg::HistorySelectedOcrNone));
        search.set_selected(2, true);
        search.set_selected(0, true);
        let list = search.selected_ocr_list();
        assert_eq!(search.selected().len(), 2);
        assert_eq!(format!("{list:?}"), "SelectedOcrList { count: 2, .. }");
        search.set_query("unchecked");
        assert_eq!(search.selected_ocr_list().markdown(Language::En), Err(Msg::HistorySelectedOcrNone));
        assert_eq!(
            list.markdown(Language::En).unwrap(),
            concat!(
                "## 2000-02-29 00:00:00Z · \\[z\\].png\n\n",
                "☆ Not in Favorites · Tags `` `tag` `` `alpha` `zeta`\n\n",
                "````text\n  hello\n```\n## example\n````\n\n",
                "## 2000-02-28 23:59:59Z · a.lumora\n\n",
                "★ Favorite · Untagged\n\n```text\ndocument\n```\n\n"
            )
        );
    }

    #[test]
    fn selected_ocr_preserves_placeholders_per_path_in_all_languages() {
        let mut movie = shot("clip.mov", Some("hidden transcript"));
        movie.kind = ItemKind::Recording;
        movie.favorite = true;
        movie.tags.insert("a\n# <tag>".into());
        let rows = Rc::new(vec![
            shot("one/same.png", Some(" \t　\n")),
            movie,
            shot("one/same.png", Some("duplicate")),
            shot("two/same.png", None),
        ]);
        let mut search = HistorySearch::new(rows, Filter::All, "");
        search.set_all_selected(true);
        for lang in Language::ALL {
            let md = search.selected_ocr_list().markdown(lang).unwrap();
            assert_eq!(md.matches("## ").count(), 3);
            assert_eq!(md.matches("same.png").count(), 2);
            assert_eq!(md.matches(Msg::HistoryFilteredOcrMissing.text(lang)).count(), 2);
            assert_eq!(md.matches(Msg::HistoryOcrRecording.text(lang)).count(), 1);
            assert_eq!(md.matches(Msg::HistoryOcrNotFavorite.text(lang)).count(), 2);
            assert!(md.contains(Msg::HistoryOcrFavorite.text(lang)));
            assert!(md.contains(Msg::HistoryOcrTags.text(lang)) && md.contains("`a # <tag>`"));
            assert!(!md.contains("transcript") && !md.contains("duplicate"));
        }
    }

    #[test]
    fn selected_json_contains_only_checked_metadata_and_summaries_in_display_order() {
        let mut first = shot("one/图\"\\片.png", Some(" \n一\t  🐈　a\"b\\c\u{0} "));
        first.tags.extend(["z\n\"".into(), "a\\".into()]);
        first.source = CaptureSource::from_window("hidden app".into(), "hidden window".into());
        let mut doc = shot("two/图\"\\片.png", Some("document"));
        doc.kind = ItemKind::Document;
        doc.favorite = true;
        doc.created_at = 0;
        let rows = Rc::new(vec![first, shot("omit.png", Some("unchecked")), doc]);
        let mut search = HistorySearch::new(rows, Filter::All, "");
        assert_eq!(search.selected_ocr_list().json(), Err(Msg::HistorySelectedJsonNone));
        search.set_selected(2, true);
        search.set_selected(0, true);
        let list = search.selected_ocr_list();
        search.set_query("omit");
        assert_eq!(search.selected_ocr_list().item_count(), 0);
        assert_eq!(list.item_count(), 2);
        let actual: serde_json::Value = serde_json::from_str(&list.json().unwrap()).unwrap();
        assert_eq!(
            actual,
            serde_json::json!([
                {"file_name": "图\"\\片.png", "created_at_utc": "2000-02-29T00:00:00Z", "tags": ["a\\", "z\n\""],
                 "favorite": false, "ocr_summary": "一 🐈 a\"b\\c\u{0}"},
                {"file_name": "图\"\\片.png", "created_at_utc": "1970-01-01T00:00:00Z", "tags": [],
                 "favorite": true, "ocr_summary": "document"}
            ])
        );
    }

    #[test]
    fn selected_json_keeps_null_summaries_and_counts_each_path_once() {
        let mut movie = shot("clip.mov", Some("not image text"));
        movie.kind = ItemKind::Recording;
        let rows = Rc::new(vec![
            shot("blank.png", Some("\t　\n")),
            shot("blank.png", Some("duplicate")),
            movie,
            shot("missing.png", None),
        ]);
        let mut search = HistorySearch::new(rows, Filter::All, "");
        search.set_all_selected(true);
        let list = search.selected_ocr_list();
        let json: serde_json::Value = serde_json::from_str(&list.json().unwrap()).unwrap();
        let entries = json.as_array().unwrap();
        assert_eq!(list.item_count(), 3);
        assert_eq!(entries.len(), list.item_count());
        assert!(entries.iter().all(|row| row.get("ocr_summary") == Some(&serde_json::Value::Null)));
    }

    #[test]
    fn selected_json_bounds_unicode_after_collapsing_whitespace() {
        let prefix = "字".repeat(159);
        let exact = format!("{prefix}🐈");
        assert_eq!(ocr_summary(&format!("  {exact}\n")), exact);
        assert_eq!(ocr_summary(&format!("{exact}尾")), format!("{prefix}…"));
        let text = format!("first{}last", "\n\t　".repeat(200));
        assert_eq!(ocr_summary(&text), "first last");
    }

    #[test]
    fn selected_tsv_escapes_every_free_text_column_and_keeps_the_full_index() {
        let long = "字🐈".repeat(100);
        let text = format!("  {long}\tline\r\nnext\rlast\n\\n\\t\0 ");
        let mut first = shot("one/图\t\\名\r\n.png", Some(&text));
        first.tags.extend(["a,\tb".into(), "c\r\nd\"\\e".into()]);
        first.source = CaptureSource::from_window("hidden app".into(), "hidden window".into());
        let mut second = shot("two/图\t\\名\r\n.png", Some("document"));
        second.kind = ItemKind::Document;
        second.created_at = 0;
        second.favorite = true;
        let rows = Rc::new(vec![first, shot("omit.png", Some("unchecked")), second]);
        let mut search = HistorySearch::new(rows, Filter::All, "");
        search.set_selected(2, true);
        search.set_selected(0, true);
        let list = search.selected_ocr_list();
        let tsv = list.tsv().unwrap();
        assert_eq!(
            tsv,
            format!(
                "file_name\tcreated_at_utc\ttags\tfavorite\tocr_text\n\
                 图\\t\\\\名\\r\\n.png\t2000-02-29T00:00:00Z\t[\"a,\\tb\",\"c\\r\\nd\\\"\\\\e\"]\tfalse\t  {long}\\tline\\r\\nnext\\rlast\\n\\\\n\\\\t\\u0000 \n\
                 图\\t\\\\名\\r\\n.png\t1970-01-01T00:00:00Z\t[]\ttrue\tdocument"
            )
        );
        assert_eq!(tsv.lines().count(), list.item_count() + 1);
        assert!(tsv.lines().all(|line| line.split('\t').count() == 5));
        assert_eq!(search.selected().len(), 2);
    }

    #[test]
    fn selected_tsv_escapes_leading_quotes_and_unicode_line_breaks_in_all_text_fields() {
        let mut row = shot("\"a\u{85}b.png", Some("\"first\u{2028}second\u{2029}\""));
        row.tags.insert("c\u{2028}d".into());
        let mut search = HistorySearch::new(Rc::new(vec![row]), Filter::All, "");
        search.set_all_selected(true);
        let tsv = search.selected_ocr_list().tsv().unwrap();
        let fields: Vec<_> = tsv.split_once('\n').unwrap().1.split('\t').collect();
        assert_eq!(fields[0], r#"\"a\u0085b.png"#);
        assert_eq!(fields[2], r#"["c\u2028d"]"#);
        assert_eq!(fields[4], r#"\"first\u2028second\u2029\""#);
    }

    #[test]
    fn selected_tsv_distinguishes_empty_states_and_keeps_unique_rows_without_text() {
        let mut movie = shot("clip.mov", Some("transcript"));
        movie.kind = ItemKind::Recording;
        let rows = Rc::new(vec![shot("a.png", Some("\t \n")), shot("a.png", Some("duplicate")), movie]);
        let mut search = HistorySearch::new(rows, Filter::All, "");
        let unchecked = search.selected_ocr_list();
        search.set_all_selected(true);
        let selected = search.selected_ocr_list();
        search.set_query("absent");
        assert_eq!(search.selected_ocr_list().tsv(), Err(Msg::HistorySelectedTsvNoMatches));
        assert_eq!(unchecked.tsv(), Err(Msg::HistorySelectedTsvNone));
        assert_eq!(selected.item_count(), 2);
        assert_eq!(
            selected.tsv().unwrap(),
            "file_name\tcreated_at_utc\ttags\tfavorite\tocr_text\n\
             a.png\t2000-02-29T00:00:00Z\t[]\tfalse\t\n\
             clip.mov\t2000-02-29T00:00:00Z\t[]\tfalse\t"
        );
    }

    #[test]
    fn selected_csv_quotes_multiline_fields_without_truncating_or_exposing_paths() {
        let long = "字🐈".repeat(100);
        let mut first = shot("one/图,\"a\"\n.png", Some(&format!("  {long},\"A\"\r\nB\rC\nD\t\\n\"")));
        first.tags.extend(["a,b".into(), "c\n\"d".into()]);
        first.source = CaptureSource::from_window("hidden app".into(), "hidden window".into());
        let mut second = shot("two/图,\"a\"\n.png", Some("document"));
        second.kind = ItemKind::Document;
        second.created_at = 0;
        second.favorite = true;
        let mut search = HistorySearch::new(Rc::new(vec![first, shot("omit.png", None), second]), Filter::All, "");
        search.set_selected(2, true);
        search.set_selected(0, true);
        let name = "\"图,\"\"a\"\"\n.png\"";
        let tags = r#""[""a,b"",""c\n\""d""]""#;
        assert_eq!(
            search.selected_ocr_list().csv().unwrap(),
            format!(
                "file_name,created_at_utc,tags,favorite,ocr_text\r\n\
                 {name},2000-02-29T00:00:00Z,{tags},false,\"  {long},\"\"A\"\"\r\nB\rC\nD\t\\n\"\"\"\r\n\
                 {name},1970-01-01T00:00:00Z,[],true,document"
            )
        );
        assert_eq!(search.selected().len(), 2);
        for separator in ['\u{85}', '\u{2028}', '\u{2029}'] {
            let mut field = String::new();
            csv_field(&mut field, &format!("A{separator}B"));
            assert_eq!(field, format!("\"A{separator}B\""));
        }
    }

    #[test]
    fn selected_csv_guards_formulas_inside_the_cell_and_preserves_ordinary_text() {
        for prefix in
            ["=", "+", "-", "@", "＝", "＋", "－", "＠", "\t", "\r", "\n", " \t=", "\u{feff} +", "\u{200b}　@"]
        {
            let value = format!("{prefix}a,\"b\"");
            let mut row = shot(&format!("{value}.png"), Some(&value));
            row.tags.insert("=tag".into());
            let mut search = HistorySearch::new(Rc::new(vec![row]), Filter::All, "");
            search.set_all_selected(true);
            assert_eq!(
                search.selected_ocr_list().csv().unwrap(),
                format!(
                    "file_name,created_at_utc,tags,favorite,ocr_text\r\n\
                     \"'{prefix}a,\"\"b\"\".png\",2000-02-29T00:00:00Z,\"[\"\"=tag\"\"]\",false,\"'{prefix}a,\"\"b\"\"\""
                )
            );
        }
        for (input, expected) in [("  -1", "'  -1"), ("'=1", "'=1"), ("a+b", "a+b"), ("a,=b", "\"a,=b\"")] {
            let mut field = String::new();
            csv_field(&mut field, input);
            assert_eq!(field, expected);
        }
    }

    #[test]
    fn selected_csv_omits_duplicates_and_distinguishes_empty_requests_from_empty_text() {
        let mut movie = shot("clip.mov", Some("transcript"));
        movie.kind = ItemKind::Recording;
        let rows = Rc::new(vec![shot("a.png", Some("\t \n")), shot("a.png", Some("duplicate")), movie]);
        let mut search = HistorySearch::new(rows, Filter::All, "");
        assert_eq!(search.selected_ocr_list().csv(), Err(Msg::HistorySelectedCsvNone));
        search.set_all_selected(true);
        let selected = search.selected_ocr_list();
        search.set_query("absent");
        assert_eq!(search.selected_ocr_list().csv(), Err(Msg::HistorySelectedCsvNoMatches));
        assert_eq!(selected.item_count(), 2);
        assert_eq!(
            selected.csv().unwrap(),
            "file_name,created_at_utc,tags,favorite,ocr_text\r\n\
             a.png,2000-02-29T00:00:00Z,[],false,\r\n\
             clip.mov,2000-02-29T00:00:00Z,[],false,"
        );
    }

    #[test]
    fn selected_ocr_rechecks_file_identity_after_the_click() {
        let dir = std::env::temp_dir().join(format!("lumora-checked-ocr-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("synthetic.png");
        std::fs::write(&path, b"original").unwrap();
        let mut item = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::default());
        item.ocr_text = Some("old text".into());
        let mut search = HistorySearch::new(Rc::new(vec![item]), Filter::All, "");
        search.set_selected(0, true);
        let list = search.selected_ocr_list();
        assert!(list.markdown(Language::En).unwrap().contains("old text"));
        let summary =
            || serde_json::from_str::<serde_json::Value>(&list.json().unwrap()).unwrap()[0]["ocr_summary"].clone();
        assert_eq!(summary(), "old text");
        assert!(list.tsv().unwrap().ends_with("\told text"));
        assert!(list.csv().unwrap().ends_with(",old text"));
        std::fs::write(&path, b"replacement").unwrap();
        let replaced = list.markdown(Language::En).unwrap();
        assert!(summary().is_null());
        assert!(list.tsv().unwrap().ends_with("\tfalse\t"));
        assert!(list.csv().unwrap().ends_with(",false,"));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
        let removed = list.markdown(Language::En).unwrap();
        assert!(summary().is_null());
        assert!(list.tsv().unwrap().ends_with("\tfalse\t"));
        assert!(list.csv().unwrap().ends_with(",false,"));
        for md in [replaced, removed] {
            assert!(md.contains("synthetic.png") && md.contains(Msg::HistoryFilteredOcrMissing.text(Language::En)));
            assert!(!md.contains("old text"));
        }
    }

    #[test]
    fn filtered_ocr_debug_omits_paths_and_text_from_event_logs() {
        let rows = Rc::new(vec![shot("private/receipt.png", Some("synthetic contents"))]);
        let list = HistorySearch::new(rows, Filter::All, "").filtered_ocr_list();
        assert_eq!(format!("{list:?}"), "FilteredOcrList { count: 1, .. }");
    }

    #[test]
    fn filtered_ocr_escapes_names_and_keeps_literal_text_with_each_local_date() {
        let mut first = shot("folder/[x](url)\n# <tag>&_`*.png", Some("  中文\n````\n## title\n<em>x</em>"));
        first.source = CaptureSource::from_window("Private App".into(), "Private Window".into());
        let mut second = shot("second.png", Some("trailing newline\n"));
        second.created_at -= 1;
        let mut search = HistorySearch::new(Rc::new(vec![first, second]), Filter::All, "");
        let list = search.filtered_ocr_list();
        search.set_query("no hits");
        // Two consecutive instants straddle local midnight. Render the click snapshot.
        let md = list.markdown(Language::En, |t| format_utc(t)[..10].to_owned()).unwrap();
        assert_eq!(
            md,
            concat!(
                "## 2000-02-29 · \\[x\\](url) \\# &lt;tag&gt;&amp;\\_\\`\\*.png\n\n",
                "`````text\n  中文\n````\n## title\n<em>x</em>\n`````\n\n",
                "## 2000-02-28 · second.png\n\n```text\ntrailing newline\n```\n\n"
            )
        );
    }

    #[test]
    fn filtered_ocr_marks_unavailable_rows_without_leaking_stale_or_recording_text() {
        let mut stale = shot("one/same.png", Some("replaced"));
        stale.file_identity = Some(SourceFile {
            #[cfg(unix)]
            device: 1,
            #[cfg(unix)]
            inode: 2,
            modified: std::time::UNIX_EPOCH,
            len: 42,
        });
        let mut video = shot("movie.mov", Some("recording"));
        video.kind = ItemKind::Recording;
        let mut rows =
            vec![stale, video, shot("empty.png", Some("")), shot("blank.png", Some(" \t\n　")), shot("none.png", None)];
        let date = |_| "2024-03-01".to_owned();
        let missing = HistorySearch::new(Rc::new(rows.clone()), Filter::All, "").filtered_ocr_list();
        let empty = HistorySearch::new(Rc::new(vec![]), Filter::All, "").filtered_ocr_list();
        let mut doc = shot("notes.lumora", Some("notes"));
        doc.kind = ItemKind::Document;
        rows.extend([doc, shot("two/same.png", Some("fresh"))]);
        let mixed = HistorySearch::new(Rc::new(rows), Filter::All, "").filtered_ocr_list();
        assert_eq!(empty.plain_text(), Err(Msg::HistoryOverviewNoLibrary));
        assert_eq!(missing.plain_text(), Err(Msg::HistoryFilteredOcrEmpty));
        assert_eq!(mixed.plain_text().unwrap(), "notes\n\nfresh");
        for lang in Language::ALL {
            assert_eq!(empty.markdown(lang, date), Err(Msg::HistoryOverviewCopyNone));
            assert_eq!(missing.markdown(lang, date), Err(Msg::HistoryFilteredOcrEmpty));
            let md = mixed.markdown(lang, date).unwrap();
            assert_eq!(md.matches("## 2024-03-01 · ").count(), 7);
            assert_eq!(md.matches("same.png").count(), 2);
            assert_eq!(md.matches(Msg::HistoryFilteredOcrMissing.text(lang)).count(), 5);
            assert!(!md.contains("replaced") && !md.contains("recording"));
            assert!(md.contains("```text\nnotes\n```") && md.contains("```text\nfresh\n```"));
        }
    }

    #[test]
    fn filtered_ocr_uses_all_ocr_search_hits_without_touching_selection() {
        let mut rows: Vec<_> = (0..245).map(|i| shot(&format!("{i}.png"), Some("plan 明天"))).collect();
        rows.push(shot("plan 明天.png", Some("only the name matches")));
        let mut search = HistorySearch::new(Rc::new(rows), Filter::All, "PLAN 明天");
        search.set_text_only(true);
        search.set_selected(1, true);
        let checked = search.selected().clone();
        let list = search.filtered_ocr_list();
        let md = list.markdown(Language::En, |_| "2025-01-02".into()).unwrap();
        assert_eq!(search.selected(), &checked);
        assert_eq!(checked.len(), 1);
        assert_eq!(md.matches("## ").count(), 245);
        assert!(md.contains("## 2025-01-02 · 244.png") && !md.contains("only the name matches"));
    }

    #[test]
    fn copy_uses_display_order_and_only_filename_headings_and_literal_text() {
        let mut first = shot("z#[a]\n&.png", Some("  中文\n```\n# body"));
        first.source = CaptureSource::from_window("Notes".into(), "Draft".into());
        let rows = Rc::new(vec![
            first,
            shot("unchecked.png", Some("hidden")),
            shot("blank.png", Some(" \t\n　")),
            shot("a.png", Some("last\n")),
        ]);
        let mut search = HistorySearch::new(rows.clone(), Filter::All, "");
        assert!(ocr_markdown_copy(&rows, search.selected()).is_none());
        for i in [3, 2, 0] {
            search.set_selected(i, true);
        }
        let report = ocr_markdown_copy(&rows, search.ocr_selection().unwrap()).unwrap();
        assert_eq!((report.exported, report.skipped), (2, 1));
        assert_eq!(
            report.markdown,
            "## z\\#\\[a\\] &amp;.png\n\n````text\n  中文\n```\n# body\n````\n\n## a.png\n\n```text\nlast\n```\n\n"
        );
    }

    #[test]
    fn copy_counts_unavailable_and_non_screenshot_rows_once_without_empty_headings() {
        let mut movie = shot("clip.mov", Some("video"));
        movie.kind = ItemKind::Recording;
        let mut document = shot("file.lumora", Some("document"));
        document.kind = ItemKind::Document;
        let rows = [
            shot("one.png", None),
            shot("two.png", Some("")),
            shot("three.png", Some(" \t\n　")),
            shot("one.png", Some("duplicate")),
            movie,
            document,
        ];
        let mut paths = HashSet::from([PathBuf::from("stale.png")]);
        assert!(ocr_markdown_copy(&rows, &paths).is_none());
        paths.extend(rows.iter().map(|row| row.path.clone()));
        let report = ocr_markdown_copy(&rows, &paths).unwrap();
        assert_eq!((report.exported, report.skipped), (0, 5));
        assert!(report.markdown.is_empty());
        for lang in Language::ALL {
            assert!(report.summary(lang).contains('5') && report.summary(lang).contains('0'));
        }
    }

    #[test]
    fn empty_manual_and_all_filtered_selections_across_pages() {
        let mut rows: Vec<_> = (0..125).map(|i| shot(&format!("match-{i}.png"), Some("body"))).collect();
        rows[4].ocr_text = None;
        rows.push(shot("hidden.png", Some("not selected")));
        rows.push(HistoryItem::new("match.mov".into(), ItemKind::Recording, FileMeta::default()));
        let rows = Rc::new(rows);
        let mut search = HistorySearch::new(rows.clone(), Filter::Screenshots, "match");
        assert!(search.ocr_selection().is_none());
        assert!(ocr_markdown_export(&rows, search.selected(), Language::En).is_none());
        search.set_selected(4, true);
        search.set_selected(1, true);
        let selected = ocr_markdown_export(&rows, search.ocr_selection().unwrap(), Language::En).unwrap();
        assert_eq!((selected.exported, selected.skipped), (1, 1));
        let headings: Vec<_> = selected.markdown.lines().filter(|s| s.starts_with("## ")).collect();
        assert_eq!(headings, ["## match-1.png", "## match-4.png"]);

        search.set_all_selected(true);
        let all = ocr_markdown_export(&rows, search.ocr_selection().unwrap(), Language::En).unwrap();
        assert_eq!((all.exported, all.skipped), (124, 1));
        assert!(all.markdown.contains("## match-124.png"));
        assert!(!all.markdown.contains("hidden.png") && !all.markdown.contains("match.mov"));
        let copy = ocr_markdown_copy(&rows, search.ocr_selection().unwrap()).unwrap();
        assert_eq!((copy.exported, copy.skipped), (124, 1));
        let headings: Vec<_> = copy.markdown.lines().filter(|s| s.starts_with("## ")).collect();
        let expected: Vec<_> = (0..125).filter(|&i| i != 4).map(|i| format!("## match-{i}.png")).collect();
        assert_eq!(headings, expected);
        search.set_all_selected(false);
        assert!(search.ocr_selection().is_none());
        search.set_all_selected(true);
        search.set_query("no results");
        assert!(search.ocr_selection().is_none());
    }

    #[test]
    fn filename_and_source_cannot_add_markup_and_ocr_stays_literal() {
        let body = "  # OCR\n````\n## not a heading\n<script>&文字\n~~~";
        let mut row = shot("a#b\\c\n[link].png", Some(body));
        row.source = CaptureSource::from_window("A & <B>".into(), "*Title*\r`x` | []".into());
        let selection = HashSet::from([row.path.clone()]);
        let md = ocr_markdown(&[row], &selection, Language::En).unwrap();
        assert_eq!(
            md,
            format!(
                "# OCR Export\n\n## a\\#b\\\\c \\[link\\].png\n\n- **Captured** 2000-02-29 00:00:00Z\n\
                 - **Source app** A &amp; &lt;B&gt;\n- **Window title** \\*Title\\* \\`x\\` \\| \\[\\]\n\n\
                 `````text\n{body}\n`````\n\n---\n\n1 with OCR · 0 skipped\n"
            )
        );
        assert!(!md.contains("virtual"));
    }

    #[test]
    fn missing_empty_and_blank_text_count_once_per_matched_path_in_each_language() {
        let rows = [
            shot("one.png", None),
            shot("two.png", Some("")),
            shot("three.png", Some(" \t\n　")),
            shot("one.png", Some("duplicate")),
        ];
        let mut paths = HashSet::from([PathBuf::from("stale.png")]);
        assert!(ocr_markdown_export(&rows, &paths, Language::En).is_none());
        paths.extend(rows.iter().map(|r| r.path.clone()));
        for lang in Language::ALL {
            let report = ocr_markdown_export(&rows, &paths, lang).unwrap();
            assert_eq!((report.exported, report.skipped), (0, 3));
            let md = &report.markdown;
            assert_eq!(md.matches(Msg::HistoryOcrMarkdownMissing.text(lang)).count(), 3);
            assert_eq!(md.matches(Msg::HistoryOcrCaptured.text(lang)).count(), 3);
            assert!(!md.contains(Msg::HistoryOcrSourceApp.text(lang)));
            assert!(!md.contains(Msg::HistoryOcrWindow.text(lang)));
            assert!(!md.contains("duplicate") && !md.contains("stale"));
            assert!(md.ends_with(&format!("{}\n", report.summary(lang))));
            assert!(report.summary(lang).contains('3') && report.summary(lang).contains('0'));
        }
    }

    #[test]
    fn window_metadata_is_optional_and_survives_rescan_and_edit() {
        let mut index = HistoryIndex::default();
        let row = shot("one.png", None);
        index.upsert(row.clone());
        assert!(!index.to_json().contains("\"source\""));
        assert_eq!(HistoryIndex::parse(&index.to_json()).unwrap(), index);
        assert_eq!(CaptureSource::from_window(" ".into(), "\n".into()), None);
        for (app, title) in [("Notes", ""), ("", "Draft")] {
            let mut window = row.clone();
            window.source = CaptureSource::from_window(app.into(), title.into());
            index.upsert(window.clone());
            index = HistoryIndex::parse(&index.to_json()).unwrap();
            index.refresh(vec![row.clone()], |_| None);
            assert_eq!(index.items[0].source, window.source);
            // A known editor save supplies the capture's source explicitly.
            let mut edited = window.clone();
            edited.modified_at += 1;
            index.upsert(edited);
            assert_eq!(index.items[0].source, window.source);
            for lang in Language::ALL {
                let md = ocr_markdown(&index.items, &HashSet::from([row.path.clone()]), lang).unwrap();
                assert_eq!(md.contains(Msg::HistoryOcrSourceApp.text(lang)), !app.is_empty());
                assert_eq!(md.contains(Msg::HistoryOcrWindow.text(lang)), !title.is_empty());
            }
        }
    }

    #[test]
    fn replaced_or_unidentifiable_screenshots_never_export_the_previous_window() {
        let original = FileMeta { created: 100, modified: 101, len: 1000 };
        let mut old = HistoryItem::new("virtual/reused.png".into(), ItemKind::Screenshot, original);
        old.source = CaptureSource::from_window("Old App".into(), "Old Window".into());
        old.favorite = true;
        old.tags.insert("saved".into());
        let selected = HashSet::from([old.path.clone()]);
        for meta in [
            FileMeta { created: 200, modified: 201, len: 2000 },
            FileMeta { created: 200, ..original },
            FileMeta { modified: 102, ..original },
            FileMeta { len: 1001, ..original },
            FileMeta { created: 0, ..original },
        ] {
            for route in ["upsert", "scan", "stat"] {
                let mut index = HistoryIndex::default();
                index.upsert(old.clone());
                let replacement = HistoryItem::new(old.path.clone(), old.kind, meta);
                match route {
                    "upsert" => index.upsert(replacement),
                    "scan" => index.refresh(vec![replacement], |_| None),
                    _ => index.refresh(vec![], |p| (p == old.path).then_some(meta)),
                }
                let row = &index.items[0];
                assert_eq!(row.source, None, "{route} {meta:?}");
                assert!(row.favorite && row.tags == old.tags);
                assert!(!index.to_json().contains("Old Window"));
                for lang in Language::ALL {
                    let md = ocr_markdown(&index.items, &selected, lang).unwrap();
                    assert!(!md.contains("Old App") && !md.contains("Old Window"));
                    assert!(!md.contains(Msg::HistoryOcrSourceApp.text(lang)));
                    assert!(!md.contains(Msg::HistoryOcrWindow.text(lang)));
                }
            }
        }
    }

    #[test]
    fn a_new_explicit_source_wins_and_survives_the_next_refresh() {
        let mut old = shot("reused.png", None);
        old.source = CaptureSource::from_window("Old App".into(), "Old Window".into());
        let mut index = HistoryIndex::default();
        index.upsert(old.clone());
        let meta = FileMeta { created: old.created_at + 1, modified: old.created_at + 1, len: 75 };
        let fresh = HistoryItem::new(old.path.clone(), old.kind, meta);
        let source = CaptureSource::from_window("New App".into(), String::new());
        index.upsert(HistoryItem { source: source.clone(), ..fresh.clone() });
        index.refresh(vec![fresh], |_| None);
        index.refresh(vec![], |p| (p == old.path).then_some(meta));
        assert_eq!(index.items[0].source, source);
        assert!(!index.to_json().contains("Old Window"));
        index.upsert(HistoryItem::new(old.path, ItemKind::Recording, meta));
        assert_eq!(index.items[0].source, None);
    }

    #[test]
    fn source_follows_the_same_capture_across_primary_files_but_ocr_does_not() {
        let mut png = shot("sample.png", Some("old image"));
        let doc = HistoryItem::new("virtual/sample.lumora".into(), ItemKind::Document, FileMeta::default());
        png.document = Some(doc.path.clone());
        let source = CaptureSource::from_window("Notes".into(), "Draft".into());
        let mut index = HistoryIndex::default();
        index.upsert(HistoryItem { source: source.clone(), ..png.clone() });
        index.refresh(vec![doc], |_| None);
        assert_eq!(index.items.len(), 1);
        assert_eq!(index.items[0].source, source);
        assert_eq!(index.items[0].ocr_text, None);
        png.ocr_text = None;
        index.upsert(png);
        assert_eq!(index.items.len(), 1);
        assert_eq!(index.items[0].source, source);
        assert_eq!(index.items[0].ocr_text, None);
    }

    #[test]
    fn both_readmes_cover_the_localized_history_export() {
        use std::io::{BufRead, BufReader};
        use std::path::Path;

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (file, lang, terms) in [
            (
                "README.md",
                Language::En,
                ["filtered", "disabled", "source app", "window title", "skipped", "Repeated clicks", "replaced"],
            ),
            ("README.zh-CN.md", Language::ZhHans, ["筛选", "禁用", "来源应用", "窗口标题", "跳过", "重复点按", "替换"]),
        ] {
            let reader = BufReader::new(std::fs::File::open(root.join(file)).unwrap());
            let entry = reader
                .lines()
                .map(Result::unwrap)
                .skip_while(|line| !line.contains(Msg::HistoryExportOcr.text(lang)))
                .take_while(|line| line.contains(Msg::HistoryExportOcr.text(lang)) || line.starts_with("  "))
                .collect::<Vec<_>>()
                .join(" ");
            for term in terms.into_iter().chain([Msg::HistorySelectAll.text(lang), "UTC", "OCR Markdown"]) {
                assert!(entry.contains(term), "{file} is missing {term}");
            }
        }
    }
}
