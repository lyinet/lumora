use super::glossary::{Error, MAX_TERMS, MAX_TERM_CHARS};
use super::*;
use crate::history::{FileMeta, ItemKind};
use Direction::*;

fn compare(text: &str, direction: Direction, lang: Language, terms: &str) -> Translation {
    let glossary = Glossary::parse(terms.into()).unwrap();
    Translation::translate(text, direction, lang, &glossary).unwrap()
}

#[test]
fn alignment_keeps_blank_lines_indentation_and_unicode_separators() {
    let source = " Hello World!\r\n\r\n\tSave file\r  \n42\u{85}📷\u{2028}Save  file\u{2029}end\n";
    let t = compare(source, ToChinese, Language::En, "");
    let rows: Vec<_> = t.rows().iter().map(|r| r.original.as_str()).collect();
    assert_eq!(rows, [" Hello World!", "", "\tSave file", "  ", "42", "📷", "Save  file", "end", ""]);
    assert_eq!(t.copy_line(0), Some(" 你好世界!"));
    assert_eq!(t.copy_line(2), Some("\t保存文件"));
    for n in [1, 3, 8, 9, usize::MAX] {
        assert_eq!(t.copy_line(n), None);
    }
    assert_eq!(t.copy_all(), " 你好世界!\n\n\t保存文件\n  \n42\n📷\n保存  文件\nend\n");
}

#[test]
fn phrases_words_and_both_scripts_are_directional() {
    for lang in Language::ALL {
        let t = compare("SAVE AS\nOpen file\nSave changes\nPlease wait", ToChinese, lang, "");
        let expected = if lang == Language::ZhHant {
            "另存新檔\n開啟檔案\n儲存變更\n請稍候"
        } else {
            "另存为\n打开文件\n保存更改\n请稍候"
        };
        assert_eq!(t.copy_all(), expected);
        assert_eq!(
            compare("打開\n開啟檔案\n截图保存\n另存为", ToEnglish, lang, "").copy_all(),
            "打開\nopen file\nscreenshot save\nsave as"
        );
        assert_eq!(compare("保存\nSave", ToChinese, lang, "").copy_line(0), Some("保存"));
        assert_eq!(compare("保存\nSave", ToEnglish, lang, "").copy_all(), "save\nSave");
    }
}

#[test]
fn custom_terms_win_even_inside_a_phrase_and_are_never_retranslated() {
    let terms = "save = 存盘\nSave as = 换名存盘\nname = 称呼\nLumora = Save\n世界 = World";
    let t = compare("SAVE AS\nsave file name\nLumora\nsafe", ToChinese, Language::En, terms);
    assert_eq!(t.copy_all(), "换名存盘\n存盘文件称呼\nSave\nsafe");
    assert_eq!(
        compare("换名存盘\n存盘称呼\nSave", ToEnglish, Language::En, terms).copy_all(),
        "Save as\nsave name\nLumora"
    );
    assert_eq!(compare("你好世界", ToEnglish, Language::ZhHans, "Earth = 世界").copy_all(), "hello Earth");
    assert_eq!(compare("hello WORLD", ToChinese, Language::En, "world = 星球").copy_all(), "你好星球");
}

#[test]
fn unmatched_text_and_technical_identifiers_survive() {
    let source = "SaveAs saved Save2 user_name funSave éSave Saveé\nhttps://example.invalid/save/file name@example.invalid\nfile.png 5.20 🧩\tXYZ-97";
    assert_eq!(compare(source, ToChinese, Language::En, "").copy_all(), source);
    assert_eq!(compare("Open file.png (Save)", ToChinese, Language::En, "").copy_all(), "打开 file.png (保存)");
    assert_eq!(compare("file name.txt", ToChinese, Language::En, "").copy_all(), "文件 name.txt");
    assert_eq!(compare("Zeta 🪴\t123", ToEnglish, Language::En, "").copy_all(), "Zeta 🪴\t123");
}

#[test]
fn glossary_rejects_broken_ambiguous_and_unbounded_pairs() {
    for s in ["save", "save = ", "= 存", "a = b = c", "a = 一\u{2028}二", "a\tb = 存"] {
        assert_eq!(Glossary::parse(format!("\n{s}")), Err(Error::Invalid(2)));
    }
    for pair in ["SAVE = 存盘", "other = 存"] {
        assert_eq!(Glossary::parse(format!("Save=存\r\n{pair}")), Err(Error::Duplicate(2)));
    }
    assert_eq!(Glossary::parse(format!("a={}", "字".repeat(MAX_TERM_CHARS + 1))), Err(Error::Invalid(1)));
    let terms = (0..=MAX_TERMS).map(|i| format!("en{i}=术语{i}\n")).collect();
    assert_eq!(Glossary::parse(terms), Err(Error::TooLarge));
    assert_eq!(Glossary::parse("".into()).unwrap(), Glossary::default());
}

#[test]
fn direction_and_indexed_text_respect_the_original_item() {
    let mut item = HistoryItem::new("virtual-translation.png".into(), ItemKind::Screenshot, FileMeta::default());
    let translate = |item: &HistoryItem| Translation::from_item(item, None, Language::En, &Glossary::default());
    assert_eq!(translate(&item), Err(Msg::HistoryTranslateEmpty));
    item.ocr_text = Some(" \t\n".into());
    assert_eq!(translate(&item), Err(Msg::HistoryTranslateEmpty));
    item.ocr_text = Some(" 1. 你好世界".into());
    assert_eq!(translate(&item).unwrap().direction, ToEnglish);
    assert_eq!(translate(&item).unwrap().copy_all(), " 1. hello world");
    item.ocr_text = Some("Hello".into());
    assert_eq!(translate(&item).unwrap().direction, ToChinese);
    item.kind = ItemKind::Recording;
    assert_eq!(translate(&item), Err(Msg::HistoryTranslateEmpty));
}

#[test]
fn oversized_output_is_rejected_without_returning_a_partial_copy() {
    let glossary = Glossary::parse(format!("{}=字", "a".repeat(MAX_TERM_CHARS))).unwrap();
    let text = "字".repeat(OCR_TEXT_MAX_CHARS);
    assert_eq!(Translation::translate(&text, ToEnglish, Language::En, &glossary), Err(Msg::HistoryTranslateLarge));
    let plain = Glossary::default();
    assert_eq!(Translation::translate(&text, ToEnglish, Language::En, &plain).unwrap().copy_all(), text);
    assert_eq!(Translation::translate(&(text + "1"), ToEnglish, Language::En, &plain), Err(Msg::HistoryTranslateLarge));
}
