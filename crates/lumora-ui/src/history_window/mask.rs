//! Local rules and a visual, opt-out review before creating any files.
use super::*;
use lumora_core::history::mask::{Draft, Edit, Error, Preview, Rules};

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
    size: (usize, usize),
    labels: Vec<String>,
    thumbnail: (usize, usize, Vec<u8>),
}

pub struct Confirmation {
    pub checked: Vec<bool>,
    pub archive: bool,
}

fn rows(preview: &Preview) -> Vec<Row> {
    preview
        .photos()
        .iter()
        .enumerate()
        .map(|(i, photo)| {
            let name = photo.path().file_name().unwrap_or_default().to_string_lossy().replace(['\r', '\n'], " ");
            let title = format!("{:03} · {name}", i + 1);
            let size = photo.size();
            let count = trf(Msg::HistoryMaskRegions, &[&photo.active_count()]);
            let detail = format!("{count} · {} × {} px", size.0, size.1);
            let labels = photo
                .regions()
                .iter()
                .map(|r| {
                    let kinds = r.labels.iter().map(|key| tr(*key)).collect::<Vec<_>>().join(" / ");
                    format!("{kinds} · {},{} · {} × {}", r.left, r.top, r.right - r.left, r.bottom - r.top)
                })
                .collect();
            Row { title, detail, size, labels, thumbnail: photo.thumbnail() }
        })
        .collect()
}

pub fn review(mtm: MainThreadMarker, preview: &mut Preview) -> Result<Option<Confirmation>, Error> {
    let mut edits = preview.edits();
    let mut selection = Confirmation { checked: vec![true; edits.len()], archive: false };
    let instructions = trf(Msg::HistoryMaskReview, &[&tr(Msg::HistoryArchiveView), &tr(Msg::HistoryArchiveRestore)]);
    let mut invalid = None;
    loop {
        let count: usize = preview.photos().iter().map(|p| p.active_count()).sum();
        let title = trf(Msg::HistoryMaskPreview, &[&preview.matched(), &edits.len(), &count]);
        let help = match invalid {
            Some(index) => trf(Msg::HistoryMaskAreaInvalid, &[&index]),
            None if count == 0 => format!("{}\n{instructions}", tr(Msg::HistoryMaskNone)),
            None => instructions.clone(),
        };
        let previous = edits.clone();
        let Some(apply) = dialog::show(mtm, &title, &help, &rows(preview), &mut selection, &mut edits)? else {
            return Ok(None);
        };
        // Any change to the pixels requires reviewing that exact result.
        // Invalid drafts stay editable and cannot approve an older preview.
        if edits != previous || invalid.is_some() {
            invalid = preview.update(&edits).err().map(|index| index + 1);
            continue;
        }
        if apply {
            for (checked, photo) in selection.checked.iter_mut().zip(preview.photos()) {
                *checked &= photo.active_count() != 0;
            }
            return Ok(selection.checked.contains(&true).then_some(selection));
        }
    }
}
