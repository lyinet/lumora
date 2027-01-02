//! Local rules and a visual, opt-out review before creating any files.
use super::*;
use lumora_core::history::mask::{Draft, Error, Preview, Rules};

mod dialog;

pub fn configure(mtm: MainThreadMarker) -> Option<Rules> {
    let mut draft = Draft::default();
    let mut help = Msg::HistoryMaskRules;
    loop {
        dialog::edit(mtm, &mut draft, tr(help))?;
        if let Ok(rules) = draft.validate() {
            return Some(rules);
        }
        help = Msg::HistoryMaskInvalid;
    }
}

struct Row {
    title: String,
    detail: String,
    thumbnail: Option<(usize, usize, Vec<u8>)>,
}

pub fn review(mtm: MainThreadMarker, preview: &Preview) -> Result<Option<Vec<bool>>, Error> {
    let mut count = 0;
    let rows: Vec<_> = preview
        .photos()
        .iter()
        .enumerate()
        .map(|(i, photo)| {
            let name = photo.path().file_name().unwrap_or_default().to_string_lossy().replace(['\r', '\n'], " ");
            let title = format!("{:03} · {name}", i + 1);
            count += photo.regions().len();
            let mut parts = vec![trf(Msg::HistoryMaskRegions, &[&photo.regions().len()])];
            let mut seen = HashSet::new();
            for key in photo.regions().iter().flat_map(|r| &r.labels) {
                if seen.insert(*key) {
                    parts.push(tr(*key).to_owned());
                }
            }
            Row { title, detail: parts.join(" · "), thumbnail: photo.thumbnail() }
        })
        .collect();
    let title = trf(Msg::HistoryMaskPreview, &[&preview.matched(), &rows.len(), &count]);
    let help = trf(Msg::HistoryMaskReview, &[&tr(Msg::HistoryArchiveView), &tr(Msg::HistoryArchiveRestore)]);
    let checked = dialog::show(mtm, &title, &help, &rows)?;
    Ok(checked.filter(|values| values.contains(&true)))
}
