//! One editable grid. Changing the copy format never rebuilds the fields.
use super::*;
use lumora_core::history::ocr_table::{Format, Table};
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn};

pub fn review(mtm: MainThreadMarker, name: &str, mut table: Table) -> Result<Option<(Table, Format)>, Msg> {
    let name = name.replace(char::is_control, " ");
    let summary = trf(Msg::HistoryTableSummary, &[&name, &table.rows().len(), &table.columns()]);
    let Some((choice, edits)) = edit(mtm, &summary, &table) else { return Ok(None) };
    let format = match choice {
        0 => Format::Tsv,
        1 => Format::Markdown,
        2 => Format::Csv,
        _ => return Ok(None),
    };
    table.correct(edits)?;
    Ok(Some((table, format)))
}

fn edit(mtm: MainThreadMarker, summary: &str, table: &Table) -> Option<(isize, Vec<String>)> {
    const WIDTH: f64 = 554.0;
    const ROW: f64 = 30.0;
    const GUTTER: f64 = 38.0;
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryTableTitle)));
    alert.setInformativeText(&NSString::from_str(summary));

    let cols = table.columns() as f64;
    let cell_width = ((WIDTH - GUTTER - 20.0) / cols).max(124.0);
    let height = table.rows().len() as f64 * ROW;
    let view_height = height.min(9.0 * ROW) + 20.0;
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, WIDTH, view_height + 40.0)));
    let scroll =
        NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0.0, 40.0, WIDTH, view_height)));
    scroll.setHasVerticalScroller(true);
    scroll.setHasHorizontalScroller(true);
    let grid = FlippedView::new(mtm, cg_rect(Rect::new(0.0, 0.0, GUTTER + cols * cell_width, height)));
    let mut fields = Vec::new();
    for (r, row) in table.rows().iter().enumerate() {
        let y = r as f64 * ROW;
        let number = NSTextField::labelWithString(&NSString::from_str(&(r + 1).to_string()), mtm);
        number.setFrame(cg_rect(Rect::new(2.0, y + 4.0, GUTTER - 4.0, ROW - 6.0)));
        grid.addSubview(&number);
        for (c, value) in row.iter().enumerate() {
            let field = NSTextField::textFieldWithString(&NSString::from_str(value), mtm);
            let x = GUTTER + c as f64 * cell_width;
            field.setFrame(cg_rect(Rect::new(x, y, cell_width - 3.0, ROW - 3.0)));
            field.setUsesSingleLineMode(true);
            let label = trf(Msg::HistoryTableCell, &[&(r + 1), &(c + 1)]);
            field.setAccessibilityLabel(Some(&NSString::from_str(&label)));
            grid.addSubview(&field);
            fields.push(field);
        }
    }
    scroll.setDocumentView(Some(&grid));
    form.addSubview(&scroll);

    let title = NSString::from_str(tr(Msg::HistoryTableFormat));
    let label = NSTextField::labelWithString(&title, mtm);
    label.setFrame(cg_rect(Rect::new(0.0, 3.0, 120.0, 24.0)));
    let format = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        cg_rect(Rect::new(122.0, 0.0, 220.0, 30.0)),
        false,
    );
    format.setAccessibilityLabel(Some(&title));
    for key in [Msg::HistoryTableTsv, Msg::HistoryTableMarkdown, Msg::HistoryTableCsv] {
        format.addItemWithTitle(&NSString::from_str(tr(key)));
    }
    format.selectItemAtIndex(0);
    form.addSubview(&label);
    form.addSubview(&format);
    alert.setAccessoryView(Some(&form));
    alert.window().setInitialFirstResponder(Some(&fields[0]));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryTableCopy))).setKeyEquivalent(&NSString::new());
    if alert.runModal() != NSAlertSecondButtonReturn || !alert.window().makeFirstResponder(None) {
        return None;
    }
    Some((format.indexOfSelectedItem(), fields.iter().map(|f| f.stringValue().to_string()).collect()))
}
