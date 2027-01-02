//! Shared validation, review decisions and per-file feedback for batch watermarks.
use super::*;
use lumora_core::history::long_image::Error;
use lumora_core::history::watermark::{Draft, Failure, Invalid, Preview, Row, Stamp, Status, MAX_TEXT};

mod dialog;

pub enum Choice {
    Back,
    Cancel,
    Create,
}

pub fn configure(mtm: MainThreadMarker, draft: &mut Draft) -> Option<Stamp> {
    let mut help = tr(Msg::WatermarkHelp).to_owned();
    loop {
        dialog::edit(mtm, draft, &help)?;
        let invalid = |key| trf(Msg::WatermarkInvalid, &[&tr(key)]);
        help = match draft.rasterize(dialog::draw) {
            Ok(stamp) => return Some(stamp),
            Err(Invalid::Text) => trf(Msg::WatermarkInvalidText, &[&MAX_TEXT]),
            Err(Invalid::Position) => invalid(Msg::WatermarkPosition),
            Err(Invalid::Opacity) => invalid(Msg::WatermarkOpacity),
            Err(Invalid::Font) => invalid(Msg::WatermarkFont),
            Err(Invalid::Margin) => invalid(Msg::WatermarkMargin),
            Err(Invalid::Raster) => tr(Msg::WatermarkRender).to_owned(),
        };
    }
}

fn lines(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let status = match &row.status {
                Status::Ready { x, y } => trf(Msg::WatermarkReady, &[x, y]),
                Status::Saved(path) => {
                    trf(Msg::WatermarkSaved, &[&path.file_name().unwrap_or_default().to_string_lossy()])
                }
                Status::Failed(error) => {
                    let reason = match error {
                        Failure::Unsupported => Msg::WatermarkUnsupported,
                        Failure::DoesNotFit => Msg::WatermarkFit,
                        Failure::File(Error::Changed) => Msg::WatermarkChanged,
                        Failure::File(Error::Decode) => Msg::WatermarkDecode,
                        Failure::File(Error::Size) => Msg::WatermarkSize,
                        Failure::File(Error::Rollback) => Msg::HistoryLongRollback,
                        Failure::File(Error::Destination | Error::Write | Error::Crop) => Msg::WatermarkWrite,
                    };
                    trf(Msg::WatermarkFailed, &[&tr(reason)])
                }
            };
            format!("{}. {} · {}", i + 1, status, row.path().display()).replace(char::is_control, " ")
        })
        .collect()
}

pub fn review(mtm: MainThreadMarker, preview: &Preview) -> Choice {
    let rows = preview.rows();
    let count = rows.iter().filter(|r| matches!(r.status, Status::Ready { .. })).count();
    let title = if count == 0 {
        tr(Msg::WatermarkNoMatches).to_owned()
    } else {
        trf(Msg::WatermarkReview, &[&count, &rows.len()])
    };
    dialog::show(mtm, &title, &lines(rows), Some(preview))
}

pub fn report(mtm: MainThreadMarker, rows: &[Row]) {
    let count = rows.iter().filter(|r| matches!(r.status, Status::Saved(_))).count();
    let title = trf(Msg::WatermarkReport, &[&count, &rows.len()]);
    dialog::show(mtm, &title, &lines(rows), None);
}
