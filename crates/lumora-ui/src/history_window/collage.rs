//! Keep the preview model independent of AppKit. The save panel receives
//! exactly the last valid composition that was shown.
use super::*;
use lumora_core::history::collage::{Composition, Issue, IssueKind, Mode, Preview, Problem, Title, MAX_TITLE};
use lumora_core::history::long_image::{Layout, MAX_GAP};

mod caption;
mod dialog;

struct Draft {
    mode: Mode,
    gap: String,
    color: String,
    titles: Vec<Title>,
}

impl Draft {
    fn render(
        &self,
        preview: &Preview,
        draw: impl FnMut(&str, usize, usize, bool) -> Option<Vec<u8>>,
    ) -> Result<(Composition, String), String> {
        let layout = Layout::parse(&self.gap, &self.color).ok_or_else(|| trf(Msg::HistoryLongInvalid, &[&MAX_GAP]))?;
        let sheet = preview.compose(self.mode, layout, &self.titles, draw).map_err(|problem| match problem {
            Problem::Title(index) => trf(Msg::HistoryCollageInvalidTitle, &[&(index + 1), &MAX_TITLE]),
            Problem::Size => tr(Msg::HistoryLongSize).to_owned(),
            Problem::Render => tr(Msg::HistoryCollageRender).to_owned(),
        })?;
        let (w, h) = sheet.dimensions();
        Ok((sheet, trf(Msg::HistoryCollagePreview, &[&w, &h])))
    }
}

pub fn review(mtm: MainThreadMarker, preview: Preview) -> Option<Composition> {
    dialog::run(mtm, preview)
}

pub fn show_issues(mtm: MainThreadMarker, issues: &[Issue]) {
    let rows = issues
        .iter()
        .map(|issue| {
            let reason = match issue.kind {
                IssueKind::Missing => Msg::HistoryCollageMissing,
                IssueKind::Replaced => Msg::HistoryCollageReplaced,
                IssueKind::Unverified => Msg::HistoryCollageUnverified,
            };
            let name = issue.path.file_name().unwrap_or_default().to_string_lossy().replace(char::is_control, " ");
            format!("{}. {} · {name}", issue.index + 1, tr(reason))
        })
        .collect::<Vec<_>>();
    dialog::problems(mtm, &rows);
}
