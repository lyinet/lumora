//! One local Markdown document in history order, using indexed text only.

use std::collections::HashSet;
use std::fmt::Write;
use std::path::PathBuf;

use super::{Filter, HistoryItem, SourceFile};
use crate::format::format_utc;
use crate::i18n::{format_args_into, Language, Msg};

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
    render(items, selected, Destination::Clipboard)
}

pub fn ocr_markdown_export(items: &[HistoryItem], selected: &HashSet<PathBuf>, lang: Language) -> Option<OcrMarkdown> {
    render(items, selected, Destination::File(lang))
}

enum Destination {
    Clipboard,
    File(Language),
}

/// Count each matched path once, in snapshot order. Check the snapshot's
/// window and OCR against the same file on the worker queue.
fn render(items: &[HistoryItem], selected: &HashSet<PathBuf>, destination: Destination) -> Option<OcrMarkdown> {
    let mut remaining = selected.clone();
    let mut out = match destination {
        Destination::Clipboard => String::new(),
        Destination::File(lang) => format!("# {}\n\n", Msg::HistoryOcrMarkdownTitle.text(lang)),
    };
    let (mut exported, mut skipped) = (0, 0);
    for item in items {
        if remaining.is_empty() {
            break;
        }
        if !remaining.remove(&item.path) {
            continue;
        }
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
            // A fence longer than any run in the OCR keeps even pasted
            // Markdown, HTML and closing fences literal, including indentation.
            let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
            let fence = "`".repeat(longest.max(2) + 1);
            writeln!(out, "{fence}text").unwrap();
            out.push_str(text);
            if !text.ends_with('\n') {
                out.push('\n');
            }
            writeln!(out, "{fence}\n").unwrap();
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

/// Keep file names and window metadata on a single line and out of
/// Markdown links, emphasis, table markup and inline HTML.
fn inline(out: &mut String, value: &str) {
    for c in value.chars() {
        match c {
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => out.push(' '),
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
    use crate::history::{CaptureSource, FileMeta, HistoryIndex, HistorySearch, ItemKind};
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
