//! Read-only, scrollable breakdown of the whole history snapshot.
use super::*;
use lumora_core::history::LibraryStatistics;
use objc2_app_kit::NSAlert;

fn content(stats: &LibraryStatistics) -> (String, Vec<String>) {
    if stats.total == 0 {
        return (tr(Msg::HistoryStatsEmpty).into(), Vec::new());
    }
    let coverage = match stats.ocr_percent() {
        Some(percent) => {
            trf(Msg::HistoryStatsCoverage, &[&format!("{percent:.1}"), &stats.with_ocr, &stats.screenshots])
        }
        None => tr(Msg::HistoryStatsNoScreenshots).into(),
    };
    let summary = [
        trf(Msg::HistoryStatsTotals, &[&stats.total, &stats.favorites, &stats.archived]),
        trf(Msg::HistoryStatsScreenshots, &[&stats.screenshots]),
        coverage,
    ]
    .join("\n");
    let mut lines = vec![trf(Msg::HistoryStatsTags, &[&LibraryStatistics::TAG_LIMIT])];
    if stats.top_tags.is_empty() {
        lines.push(tr(Msg::HistoryStatsNoTags).into());
    }
    for (tag, count) in &stats.top_tags {
        lines.push(format!("{count}  ·  {tag}"));
    }
    if !stats.months.is_empty() {
        lines.push(String::new());
        lines.push(tr(Msg::HistoryStatsMonths).into());
        for (month, count) in &stats.months {
            lines.push(format!("{month}  ·  {count}"));
        }
    }
    (summary, lines)
}

pub fn show(mtm: MainThreadMarker, stats: &LibraryStatistics) {
    let (summary, lines) = content(stats);
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryStatistics)));
    alert.setInformativeText(&NSString::from_str(&summary));
    duplicates::list(mtm, &alert, &lines);
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryStatsClose)));
    alert.runModal();
}
