use super::*;
use crate::history::{FileMeta, ItemKind};
use Kind::*;

fn item(text: &str) -> HistoryItem {
    let mut item = HistoryItem::new("virtual.png".into(), ItemKind::Screenshot, FileMeta::default());
    item.ocr_text = Some(text.into());
    item
}

#[test]
fn mixed_text_is_grouped_stably_and_keeps_code_and_duplicate_rows_intact() {
    let text = "金额 ￥1,234.50元；2024年2月29日，a+b@demo.test\n\
        参见（https://demo.test/文档），www.demo.test. a+b@demo.test\n\
        ~~~sh\r\n  echo $1\r\n\r\n  echo done\r\n~~~\r\n\
        项目\t价格\u{2028}Tea\t$4\u{85}Tea\t$4";
    assert_eq!(
        extract(text).unwrap(),
        [
            (Link, "https://demo.test/文档".into()),
            (Link, "www.demo.test".into()),
            (Email, "a+b@demo.test".into()),
            (Date, "2024年2月29日".into()),
            (Amount, "￥1,234.50元".into()),
            (Amount, "$4".into()),
            (Code, "  echo $1\n\n  echo done".into()),
            (TableRow, "项目\t价格".into()),
            (TableRow, "Tea\t$4".into()),
            (TableRow, "Tea\t$4".into()),
        ]
    );
}

#[test]
fn fenced_and_unfenced_snippets_stop_before_prose_and_keep_indentation() {
    let input = "\x60\x60\x60rust\nlet n = 1;\n\x60\x60\x60\n\
        def greet(name):\n    print(name)\n说明文字\n\
        function run() {\n  const x = 2;\n  return x;\n}\n结束 2026/1/2";
    assert_eq!(
        extract(input).unwrap(),
        [
            (Date, "2026/1/2".into()),
            (Code, "let n = 1;".into()),
            (Code, "def greet(name):\n    print(name)".into()),
            (Code, "function run() {\n  const x = 2;\n  return x;\n}".into()),
        ]
    );
}

#[test]
fn separate_tables_skip_markdown_rules_and_bound_compact_link_cells() {
    let text = "|地址|联系|\r|:---|---:|\r|https://docs.test/a|b@demo.test|\n\n\
        Name    Qty\n茶叶    3\n小计\n品名，单价，数量\nTea,4,2";
    assert_eq!(
        extract(text).unwrap(),
        [
            (Link, "https://docs.test/a".into()),
            (Email, "b@demo.test".into()),
            (TableRow, "|地址|联系|".into()),
            (TableRow, "|https://docs.test/a|b@demo.test|".into()),
            (TableRow, "Name    Qty".into()),
            (TableRow, "茶叶    3".into()),
            (TableRow, "品名，单价，数量".into()),
            (TableRow, "Tea,4,2".into()),
        ]
    );
}

#[test]
fn compact_comma_cells_bound_urls_and_amounts_without_breaking_grouped_money_in_other_tables() {
    let input = "Link,Email,Cost,Qty\nhttps://demo.test/p,a@demo.test,$8,2\n\nItem|Cost\nTea|USD 1,250.00";
    let rows = extract(input).unwrap();
    assert_eq!(
        rows[..4],
        [
            (Link, "https://demo.test/p".into()),
            (Email, "a@demo.test".into()),
            (Amount, "$8".into()),
            (Amount, "USD 1,250.00".into()),
        ]
    );
    assert_eq!(rows.len(), 8);
}

#[test]
fn rejects_fragments_invalid_dates_malformed_currency_and_isolated_layout_cues() {
    for input in [
        "https://bad..test test@localhost x..y@example.test",
        "金额 $12,34 USD 3.141 15.3.2 2023年2月29日 2024-04-31",
        "A | B\n普通文字\nHello  world\n结束",
        "  indented prose\n  more prose\nsee (figure 2);",
        "~~~rust\nnot a snippet\none more line",
        "1,200,000\n2,300,000",
        "~~~\n \n~~~",
    ] {
        assert_eq!(extract(input), Err(Msg::WorkbenchNoMatches), "{input}");
    }
}

#[test]
fn pure_preview_only_reads_indexed_text_and_rejects_partial_results() {
    let mut missing = item("  ");
    missing.details.note = "www.example.test".into();
    assert_eq!(Workbench::new(missing).err(), Some(Msg::WorkbenchEmpty));
    let mut recording = item("¥99");
    recording.kind = ItemKind::Recording;
    assert_eq!(Workbench::new(recording).err(), Some(Msg::WorkbenchEmpty));
    let mut many = (0..MAX_ENTITIES).map(|i| format!(" ¥{i}")).collect::<String>();
    let panel = Workbench::new(item(&many)).unwrap();
    assert_eq!(panel.rows().len(), MAX_ENTITIES);
    assert_eq!(panel.copy_text(Some(MAX_ENTITIES)), None);
    many.push_str(" ￥10");
    assert_eq!(extract(&many), Err(Msg::WorkbenchLarge));
    assert_eq!(extract(&"字".repeat(OCR_TEXT_MAX_CHARS + 1)), Err(Msg::WorkbenchLarge));
}

#[test]
fn clipboard_is_literal_and_note_uses_localized_groups() {
    for lang in Language::ALL {
        let panel = Workbench::new(item("USD 3\nfn main() {\n    run();\n}")).unwrap();
        assert_eq!(panel.copy_text(Some(1)).unwrap(), "fn main() {\n    run();\n}");
        assert_eq!(panel.copy_text(None).unwrap(), "USD 3\nfn main() {\n    run();\n}");
        let block = format!(
            "{}\nUSD 3\n\n{}\nfn main() {{\n    run();\n}}",
            Amount.label().text(lang),
            Code.label().text(lang)
        );
        assert_eq!(panel.into_note(lang).0[0].1, [block]);
    }
}
