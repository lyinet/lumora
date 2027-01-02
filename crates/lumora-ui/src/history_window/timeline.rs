//! Presentation shared by the native timeline controls and offline tests.
use super::*;
use lumora_core::history::timeline::{Change, Comparison, Scope, Timeline};

mod dialog;
pub use dialog::show;

#[derive(Clone, Copy)]
enum Navigation {
    Group(Scope),
    Pair(usize),
    Previous,
    Next,
}

fn navigate(series: &mut Timeline, action: Navigation) {
    match action {
        Navigation::Group(scope) => series.set_scope(scope),
        Navigation::Pair(i) => series.select_pair(i),
        Navigation::Previous => series.select_pair(series.position().saturating_sub(1)),
        Navigation::Next => series.select_pair(series.position() + 1),
    }
}

fn target(series: &Timeline, later: bool) -> Option<HistoryItem> {
    let (first, second) = series.pair();
    if later {
        second.cloned()
    } else {
        Some(first.clone())
    }
}

fn moment(series: &Timeline, row: &HistoryItem, date: &impl Fn(u64) -> String) -> String {
    let marker = if row.path == series.anchor().path { "★ " } else { "" };
    format!("{marker}{}", date(row.created_at))
}

fn pair_labels(series: &Timeline, date: &impl Fn(u64) -> String) -> Vec<String> {
    let dates: Vec<_> = series.moments().map(|item| moment(series, item, date)).collect();
    if dates.len() == 1 {
        return dates;
    }
    dates
        .windows(2)
        .enumerate()
        .map(|(i, pair)| {
            let number = trf(Msg::TimelinePair, &[&(i + 1), &series.pair_count()]);
            format!("{number} · {} → {}", pair[0], pair[1])
        })
        .collect()
}

fn caption(series: &Timeline, item: &HistoryItem, date: &impl Fn(u64) -> String) -> String {
    let mut parts = vec![moment(series, item, date)];
    if let Some(source) = &item.source {
        for field in [&source.app, &source.window_title] {
            if !field.trim().is_empty() {
                parts.push(field.trim().replace(char::is_control, " "));
            }
        }
    }
    parts.push(item.path.to_string_lossy().replace(char::is_control, " "));
    parts.join(" · ")
}

/// Ranges are in NSString code units. The sign is highlighted too, so a
/// blank-line edit is visible and color isn't the only signal.
#[derive(Debug, PartialEq, Eq)]
struct Highlight {
    start: usize,
    length: usize,
    change: Change,
}

struct Page {
    earlier: String,
    later: Option<String>,
    summary: String,
    body: String,
    highlights: Vec<Highlight>,
}

fn page(series: &Timeline, date: &impl Fn(u64) -> String) -> Page {
    let (first, second) = series.pair();
    let mut earlier = caption(series, first, date);
    let later = second.map(|item| trf(Msg::TimelineLater, &[&caption(series, item, date)]));
    if later.is_some() {
        earlier = trf(Msg::TimelineEarlier, &[&earlier]);
    }
    let mut body = String::new();
    let mut highlights = Vec::new();
    let summary = match series.comparison() {
        Comparison::Single => {
            body = first
                .ocr_text
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| tr(Msg::TimelineMissing).into());
            tr(Msg::TimelineSingle).into()
        }
        Comparison::Missing { earlier, later } => {
            let reason = if earlier && later {
                Msg::TimelineMissing
            } else if earlier {
                body = second.and_then(|row| row.ocr_text.clone()).unwrap_or_default();
                Msg::TimelineMissingEarlier
            } else {
                body = first.ocr_text.clone().unwrap_or_default();
                Msg::TimelineMissingLater
            };
            tr(reason).into()
        }
        Comparison::Unchanged => {
            body = first.ocr_text.clone().unwrap_or_default();
            tr(Msg::TimelineUnchanged).into()
        }
        Comparison::Lines(lines) => {
            let (mut removed, mut added, mut offset) = (0, 0, 0);
            for line in lines {
                let prefix = match line.change {
                    Change::Context => "  ",
                    Change::Removed => {
                        removed += 1;
                        "− "
                    }
                    Change::Added => {
                        added += 1;
                        "+ "
                    }
                };
                let length = prefix.encode_utf16().count() + line.text.encode_utf16().count();
                if line.change != Change::Context {
                    highlights.push(Highlight { start: offset, length, change: line.change });
                }
                body.push_str(prefix);
                body.push_str(line.text);
                body.push('\n');
                offset += length + 1;
            }
            trf(Msg::TimelineSummary, &[&removed, &added])
        }
    };
    Page { earlier, later, summary, body, highlights }
}
