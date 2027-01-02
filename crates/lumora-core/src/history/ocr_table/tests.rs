use super::*;
use crate::geometry::Rect;

fn grid(text: &str) -> Table {
    Table::from_text(text).unwrap()
}

#[test]
fn fixed_width_rows_keep_phrases_and_skip_missing_columns() {
    let text = "Order details\r\nProduct      Units    Price\r\nGreen tea    2        4.00\r\n\
                Oolong                5.50\r\n             3        6.00\r\nSubtotal     5\r\nThank you";
    let table = grid(text);
    assert_eq!(table.rows().len(), 5);
    assert_eq!(table.columns(), 3);
    assert_eq!(table.rows()[1], ["Green tea", "2", "4.00"]);
    assert_eq!(table.rows()[2], ["Oolong", "", "5.50"]);
    assert_eq!(table.rows()[3], ["", "3", "6.00"]);
    assert_eq!(table.rows()[4], ["Subtotal", "5", ""]);
}

#[test]
fn row_breaks_mixed_crlf_and_cr_must_not_merge_two_records() {
    let table = grid("SKU\tQty\tPrice\r\nA\t\t12\rB\t5\t8");
    assert_eq!((table.rows().len(), table.columns()), (3, 3));
    assert_eq!(table.render(Format::Tsv), "SKU\tQty\tPrice\nA\t\t12\nB\t5\t8");
    assert_eq!(
        table.render(Format::Markdown),
        "| SKU | Qty | Price |\n| --- | --- | --- |\n| A |  | 12 |\n| B | 5 | 8 |"
    );
}

#[test]
fn row_breaks_cr_only_preserve_fixed_width_columns() {
    let table = grid("Item    Qty    Cost\rTea            4\rCake    2      8");
    assert_eq!(table.render(Format::Tsv), "Item\tQty\tCost\nTea\t\t4\nCake\t2\t8");
}

#[test]
fn row_breaks_unicode_next_line_keeps_separate_rows() {
    let table = grid("品名\t數量\u{85}茶\t2\u{85}水\t3");
    assert_eq!(table.render(Format::Tsv), "品名\t數量\n茶\t2\n水\t3");
}

#[test]
fn row_breaks_crlf_is_one_separator_and_blank_lines_still_split_blocks() {
    let table = grid("A\tB\r\n1\t2\r\n\r\nC\tD\u{2028}3\t4\u{2029}5\t6");
    assert_eq!(table.render(Format::Tsv), "C\tD\n3\t4\n5\t6");
    assert_eq!(grid("A\tB\r\n1\t2").render(Format::Tsv), "A\tB\n1\t2");
}

#[test]
fn a_wider_heading_cannot_pull_amounts_into_a_missing_quantity_column() {
    let table = grid("Description  Qty  Amount\nTea  2    4.00\nPie  3    6.00\nJam       2.00");
    assert_eq!(table.rows()[3], ["Jam", "", "2.00"]);
}

#[test]
fn tsv_keeps_quote_and_invisible_prefixes_from_changing_pasted_cells() {
    let table = grid("ID\tValue\nA\t\u{feff}=1+2\nB\t\u{200b}＋2\nC\t\"quoted\"\nD\t+12");
    assert_eq!(table.render(Format::Tsv), "ID\tValue\nA\t'\u{feff}=1+2\nB\t'\u{200b}＋2\nC\t'\"quoted\"\nD\t+12");
}

#[test]
fn tabs_preserve_explicit_empty_edges_and_adjacent_empty_cells() {
    let table = grid("\tName\tCost\tTax\n42\tTea\t\t\n43\t\t\t0.12\n44\tCake");
    assert_eq!(table.render(Format::Tsv), "\tName\tCost\tTax\n42\tTea\t\t\n43\t\t\t0.12\n44\tCake\t\t");
}

#[test]
fn cjk_visual_width_and_internal_merged_rows() {
    let table = grid("品名　數量　價格\n茶    12    4\n合計金額    48\n下午場\n咖啡  1     9");
    assert_eq!(table.rows()[2], ["合計金額", "", "48"]);
    assert_eq!(table.rows()[3], ["下午場", "", ""]);
    assert_eq!(table.rows()[4], ["咖啡", "1", "9"]);
}

#[test]
fn select_strongest_contiguous_block_and_first_on_ties() {
    let table = grid("A\tB\n1\t2\n\nNotes\n\nC\tD\n3\t4\n5\t6\n\nE\tF\n7\t8\n9\t0");
    assert_eq!(table.render(Format::Tsv), "C\tD\n3\t4\n5\t6");
}

#[test]
fn reject_paragraphs_isolated_and_misaligned_gaps() {
    for text in [
        "",
        " \n ",
        "only  one  row",
        "One line\nTwo words",
        "第一行\n第二行",
        "A  B\n\nC  D",
        "Hello.  Next sentence\nUnrelated long introduction.  Another sentence",
        "\tIndented\n\tParagraph",
        "List\n    one\n    two",
    ] {
        assert_eq!(Table::from_text(text).err(), Some(Msg::HistoryTableEmpty), "{text:?}");
    }
}

fn run(value: &str, x: f64, y: f64, w: f64) -> TextBox {
    TextBox::new(value, Rect::new(x, y, w, 10.0))
}

#[test]
fn shuffled_observations_allow_jitter_word_gaps_and_missing_values() {
    let boxes = [
        run("Qty", 93., 1., 20.),
        run("Tea", 34., 18., 16.),
        run("Price", 152., 0., 32.),
        run("Item", 0., 0., 20.),
        run("Green", 1., 17., 30.),
        run("4", 103., 19., 10.),
        run("8.50", 157., 19., 27.),
        run("總", 1., 35., 10.),
        run("計", 12., 35., 10.),
        run("34", 171., 36., 13.),
    ];
    let table = Table::from_boxes(&boxes).unwrap();
    assert_eq!(table.render(Format::Tsv), "Item\tQty\tPrice\nGreen Tea\t4\t8.50\n總計\t\t34");
}

#[test]
fn sparse_columns_are_recovered_without_any_complete_row() {
    let mut boxes = vec![
        run("Item", 0., 0., 24.),
        run("Amount", 120., 0., 40.),
        run("Green", 1., 20., 22.),
        run("tea", 26., 21., 14.),
        run("12", 64., 19., 16.),
        run("3", 72., 38., 8.),
        run("7.50", 136., 39., 24.),
        run("Total", 0., 60., 81.),
        run("9", 152., 60., 8.),
    ];
    boxes.reverse();
    let table = Table::from_boxes(&boxes).unwrap();
    assert_eq!(table.rows(), [["Item", "", "Amount"], ["Green tea", "12", ""], ["", "3", "7.50"], ["Total", "", "9"],]);
}

#[test]
fn lone_quantity_between_repeated_columns_must_not_be_exported_as_a_price() {
    // No row contains all three columns. Only Tea has a quantity and no price.
    let boxes = [
        run("Price", 136., 0., 24.),
        run("Tea", 1., 20., 20.),
        run("4.50", 137., 40., 23.),
        run("Item", 0., 0., 25.),
        run("2", 72., 21., 8.),
        run("Cake", 0., 40., 24.),
    ];
    let table = Table::from_boxes(&boxes).unwrap();
    assert_eq!(table.rows(), [["Item", "", "Price"], ["Tea", "2", ""], ["Cake", "", "4.50"]]);
    assert_eq!(table.render(Format::Csv), "Item,,Price\r\nTea,2,\r\nCake,,4.50");
    assert_eq!(table.render(Format::Tsv), "Item\t\tPrice\nTea\t2\t\nCake\t\t4.50");
    assert_eq!(
        table.render(Format::Markdown),
        "| Item |  | Price |\n| --- | --- | --- |\n| Tea | 2 |  |\n| Cake |  | 4.50 |"
    );
}

#[test]
fn one_offset_value_beyond_the_repeated_columns_does_not_widen_the_grid() {
    let boxes = [
        run("Item", 0., 0., 24.),
        run("Price", 120., 0., 24.),
        run("Tea", 0., 20., 20.),
        run("2", 160., 20., 8.),
        run("Cake", 1., 40., 24.),
        run("4.50", 121., 40., 23.),
    ];
    assert_eq!(Table::from_boxes(&boxes).unwrap().render(Format::Csv), "Item,Price\r\nTea,2\r\nCake,4.50");
}

#[test]
fn merged_edges_and_inside_labels_start_in_the_first_covered_column() {
    let boxes = [
        run("Report", 1., 0., 144.),
        run("A", 0., 20., 25.),
        run("B", 60., 20., 25.),
        run("C", 120., 20., 25.),
        run("Combined", 16., 40., 69.),
        run("3", 121., 40., 25.),
        run("4", 0., 60., 25.),
        run("5", 60., 60., 25.),
        run("6", 120., 60., 25.),
        run("End", 0., 80., 145.),
    ];
    let table = Table::from_boxes(&boxes).unwrap();
    assert_eq!(
        table.rows(),
        [["Report", "", ""], ["A", "B", "C"], ["Combined", "", "3"], ["4", "5", "6"], ["End", "", ""],]
    );
}

#[test]
fn spanning_label_does_not_move_to_its_right_edge() {
    let boxes = [
        run("A", 0., 0., 25.),
        run("B", 60., 0., 25.),
        run("C", 120., 0., 25.),
        run("A and B", 2., 20., 83.),
        run("3", 121., 20., 25.),
        run("4", 0., 40., 25.),
        run("5", 60., 40., 25.),
        run("6", 120., 40., 25.),
    ];
    assert_eq!(Table::from_boxes(&boxes).unwrap().rows()[1], ["A and B", "", "3"]);
}

#[test]
fn nearby_words_and_separate_sections_do_not_make_tables() {
    let mut boxes =
        vec![run("A", 0., 0., 18.), run("B", 22., 0., 18.), run("C", 0., 18., 18.), run("D", 22., 18., 18.)];
    assert_eq!(Table::from_boxes(&boxes).err(), Some(Msg::HistoryTableEmpty));
    boxes[1] = run("B", 60., 0., 18.);
    boxes[2] = run("C", 0., 90., 18.);
    boxes[3] = run("D", 60., 90., 18.);
    assert_eq!(Table::from_boxes(&boxes).err(), Some(Msg::HistoryTableEmpty));
    boxes[2] = run("C", f64::NAN, 18., 18.);
    assert_eq!(Table::from_boxes(&boxes).err(), Some(Msg::HistoryTableEmpty));
}

#[test]
fn corrected_grid_escapes_markdown_and_protects_tsv_boundaries() {
    let mut table = grid("Item\tAmount\nTea\t4\nCake\t5");
    let values = ["Item", "Amount", "a|b\\c", "-4.25", "<&>\t\nend", "=1+2"];
    table.correct(values.map(String::from).into()).unwrap();
    assert_eq!(table.render(Format::Tsv), "Item\tAmount\na|b\\c\t-4.25\n<&>  end\t'=1+2");
    assert_eq!(
        table.render(Format::Markdown),
        "| Item | Amount |\n| --- | --- |\n| a\\|b\\\\c | -4.25 |\n| &lt;&amp;&gt;  end | =1+2 |"
    );
    assert!(table.correct(vec!["x".into()]).is_err());
    assert!(table.correct(vec![String::new(); 6]).is_err());
    assert_eq!(table.rows()[1][0], "a|b\\c");
}

#[test]
fn csv_quotes_multiline_edits_and_preserves_empty_edges_and_signed_numbers() {
    let mut table = grid("Name\tQty\tPrice\nA\t1\t2\nB\t3\t4");
    let values = ["Name", "Qty", "Price", "a,\"b\"\n茶", "", "-1.25", "", "=SUM(1,2)", ""];
    table.correct(values.map(String::from).into()).unwrap();
    assert_eq!(table.render(Format::Csv), "Name,Qty,Price\r\n\"a,\"\"b\"\"\n茶\",,-1.25\r\n,\"'=SUM(1,2)\",");
    assert_eq!(table.render(Format::Tsv), "Name\tQty\tPrice\na,\"b\" 茶\t\t-1.25\n\t'=SUM(1,2)\t");
    assert_eq!(table.rows()[2], ["", "=SUM(1,2)", ""]);
}

#[test]
fn cap_grid_before_allocating_padded_cells() {
    let mut text = "A\tB\n".repeat(MAX_CELLS / 2);
    assert_eq!(grid(&text).rows().len(), MAX_CELLS / 2);
    text.push_str("C\tD");
    assert_eq!(Table::from_text(&text).err(), Some(Msg::HistoryTableLarge));
}
