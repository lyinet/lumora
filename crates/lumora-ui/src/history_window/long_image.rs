//! Native inputs are isolated so tests can drive the same review and retry loops.
use super::*;
use lumora_core::history::long_image::{Composition, Error, Layout, Preview, Selection, MAX_GAP};

mod dialog;

enum Action {
    Move(usize, usize),
    Review,
}

struct Setup {
    gap: String,
    color: String,
}

fn numbered(index: usize, path: &std::path::Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy().replace(['\r', '\n'], " ");
    format!("{}. {name}", index + 1)
}

pub fn configure(mtm: MainThreadMarker, mut selection: Selection) -> Option<(Selection, Layout)> {
    let mut setup = Setup { gap: "0".into(), color: "#FFFFFF".into() };
    let mut help = tr(Msg::HistoryLongHelp).to_owned();
    loop {
        let names: Vec<_> = selection.paths().enumerate().map(|(i, path)| numbered(i, path)).collect();
        match dialog::arrange(mtm, &names, &mut setup, &help)? {
            Action::Move(from, to) => {
                if !selection.move_to(from, to) {
                    return None;
                }
            }
            Action::Review => {
                if let Some(layout) = Layout::parse(&setup.gap, &setup.color) {
                    return Some((selection, layout));
                }
                help = trf(Msg::HistoryLongInvalid, &[&MAX_GAP]);
            }
        }
    }
}

struct Row {
    name: String,
    path: String,
    suggestion: String,
}

pub fn review(mtm: MainThreadMarker, preview: Preview) -> Option<Composition> {
    let rows: Vec<_> = preview
        .rows()
        .enumerate()
        .map(|(i, (path, w, h, suggestion))| Row {
            name: format!("{} · {w} × {h}", numbered(i, path)),
            path: path.to_string_lossy().into_owned(),
            suggestion: trf(Msg::HistoryLongSuggestion, &[&suggestion]),
        })
        .collect();
    let mut draft = vec!["0".to_owned(); rows.len()];
    let mut help = Msg::HistoryLongTrimHelp;
    loop {
        dialog::crop(mtm, &rows, &mut draft, tr(help))?;
        let trims = draft.iter().map(|text| text.trim().parse::<usize>()).collect::<Result<Vec<_>, _>>();
        help = match trims {
            Ok(values) => match preview.dimensions(&values) {
                Ok(_) => return preview.compose(values).ok(),
                Err(Error::Size) => Msg::HistoryLongSize,
                Err(_) => Msg::HistoryLongCrop,
            },
            Err(_) => Msg::HistoryLongCrop,
        };
    }
}
