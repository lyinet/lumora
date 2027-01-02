//! Review the library fields separately from the data in the PNG file.
use super::*;
use lumora_core::format::format_utc;
use lumora_core::history::metadata::{Mode, Preview};
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn};

fn field(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return tr(Msg::MetadataUnknown).into();
    }
    value.replace(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'), " ")
}

fn details(preview: &Preview) -> Vec<String> {
    let (app, window) = preview.source();
    let (width, height) = preview.dimensions();
    let mut lines = vec![
        trf(Msg::MetadataImage, &[&field(preview.filename()), &width, &height]),
        trf(Msg::MetadataTime, &[&format_utc(preview.captured())]),
        trf(Msg::MetadataApp, &[&field(app)]),
        trf(Msg::MetadataWindow, &[&field(window)]),
        String::new(),
        tr(Msg::MetadataEmbedded).into(),
    ];
    let embedded = preview.embedded();
    if preview.bytes(Mode::Strip) == preview.bytes(Mode::Keep) {
        lines.push(tr(Msg::MetadataNone).into());
    } else {
        lines.push(trf(Msg::MetadataCounts, &[&embedded.text, &embedded.exif, &embedded.color, &embedded.other]));
        if let Some((x, y, meters)) = embedded.resolution {
            let label = if meters { Msg::MetadataResolution } else { Msg::MetadataRatio };
            lines.push(trf(label, &[&x, &y]));
        }
    }
    lines
}

pub fn review(mtm: MainThreadMarker, preview: &Preview) -> Option<Mode> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::MetadataTitle)));
    let mut summary = vec![
        tr(Msg::MetadataPreview).to_owned(),
        trf(Msg::MetadataStripPreview, &[&preview.bytes(Mode::Strip)]),
        trf(Msg::MetadataKeepPreview, &[&preview.bytes(Mode::Keep)]),
        String::new(),
        tr(Msg::MetadataHelp).to_owned(),
    ];
    if preview.embedded().color > 0 {
        summary.push(tr(Msg::MetadataColor).to_owned());
    }
    alert.setInformativeText(&NSString::from_str(&summary.join("\n")));
    duplicates::list(mtm, &alert, &details(preview));
    for key in [Msg::HistoryStatsClose, Msg::MetadataStrip, Msg::MetadataKeep] {
        alert.addButtonWithTitle(&NSString::from_str(tr(key)));
    }
    match alert.runModal() {
        result if result == NSAlertSecondButtonReturn => Some(Mode::Strip),
        result if result == NSAlertThirdButtonReturn => Some(Mode::Keep),
        _ => None,
    }
}
