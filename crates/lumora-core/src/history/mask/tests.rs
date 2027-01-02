use super::*;

fn custom() -> Draft {
    Draft { phone: false, email: false, id: false, bank_card: false, keywords: String::new(), pattern: String::new() }
}

#[test]
fn bounded_regex_checks_unicode_alternatives_classes_escapes_and_repeats() {
    let pattern = Pattern::parse(r"^单号[：:]\s*[A-Z]{2,4}-\d{3}$|^REF\.\w+$").unwrap();
    for text in ["单号：  AB-007", "单号:ABCD-123", "REF.测试_3"] {
        assert!(pattern.matches(text), "{text}");
    }
    for text in ["", "单号:ab-123", "单号:A-123", "单号:ABCDE-123", "单号:AB-1234", "XREF.3", "REF_3"] {
        assert!(!pattern.matches(text), "{text}");
    }
    assert!(Pattern::parse(r"[^a-z]+[0-9]{2,}x?").unwrap().matches("abc#123x"));
    assert!(Pattern::parse(r"^a*ab$").unwrap().matches("aaab"));
    assert!(Pattern::parse(r"^a.a$").unwrap().matches("a文a"));
    let dense = Pattern::parse(&format!("{}z", "a*".repeat(60))).unwrap();
    assert!(!dense.matches(&"a".repeat(4096)));
}

#[test]
fn empty_invalid_or_unbounded_rule_sets_cannot_start_scans() {
    assert!(matches!(custom().validate(), Err(Error::Rules)));
    for pattern in ["[", "[z-a]", "[]", "a{3,2}", "a{257}", "a{", ".*", "a||b", "a|", "^$", "a**", "(a)", "\\", r"\1"] {
        assert!(matches!(Draft { pattern: pattern.into(), ..custom() }.validate(), Err(Error::Rules)), "{pattern}");
    }
    assert!(Draft { pattern: "x".repeat(129), ..custom() }.validate().is_err());
    assert!(Draft { keywords: "q,".repeat(33), ..custom() }.validate().is_err());
    assert!(Draft { keywords: "文".repeat(513), ..custom() }.validate().is_err());
}

#[test]
fn builtins_cover_synthetic_ocr_variations_including_invalid_id_checksums() {
    let rules = Draft::default().validate().unwrap();
    for (value, label) in [
        ("+1 202 555 0100", Msg::RedactPhone),
        ("１３８ ００００ ００００", Msg::RedactPhone),
        ("a.test+1@example.invalid", Msg::RedactEmail),
        ("test @ example.invalid", Msg::RedactEmail),
        ("编号：000000 00000000 000x", Msg::RedactIdCard),
        ("000000000000000000", Msg::RedactIdCard),
        ("000000000000000", Msg::RedactIdCard),
    ] {
        assert!(rules.labels(value).contains(&label), "{label:?}");
    }
    for text in ["2027-01-02", "a@b", "0000000000000000000", "00000000000000000", "not sensitive"] {
        assert!(rules.labels(text).is_empty(), "{text}");
    }
    let rules =
        Draft { keywords: "示例，EXAMPLE".into(), pattern: r"test\+\d+".into(), ..custom() }.validate().unwrap();
    assert_eq!(rules.labels("test+1@example.invalid"), [Msg::HistoryMaskKeyword, Msg::HistoryMaskRegex]);
    assert!(rules.labels("000000000000000000").is_empty());
}

#[test]
fn reviewed_cards_require_issuer_length_and_luhn_without_needing_a_nearby_label() {
    let rules = Draft { bank_card: true, ..custom() }.validate().unwrap();
    for value in ["4242424242424242", "4242 4242 4242 4242", "４２４２－４２４２－４２４２－４２４２"]
    {
        assert_eq!(rules.labels(value), [Msg::RedactBankCard]);
    }
    for value in [
        "4242 4242 4242 4243",
        "0000000000000000",
        "424242424242",
        "42424242424242420",
        "订单 4242424242424242",
        "tracking: 4242 4242 4242 4242",
        "x4242424242424242",
        "4242424242424242z",
    ] {
        assert!(rules.labels(value).is_empty());
    }
    let boxes: Vec<_> = (0..4).map(|i| TextBox::new("4242", Rect::new(i as f64 * 25., 1., 22., 8.))).collect();
    let regions = rules.regions(&boxes, 100, 10).unwrap();
    assert_eq!(regions, [Region { left: 0, top: 0, right: 99, bottom: 10, labels: vec![Msg::RedactBankCard] }]);
    let off = Draft { bank_card: false, ..Draft::default() }.validate().unwrap();
    assert!(off.regions(&boxes, 100, 10).unwrap().is_empty());
}

#[test]
fn each_builtin_can_be_switched_off_without_suppressing_other_categories() {
    for (label, value, misses) in [
        (Msg::RedactPhone, "１３８ ００００ ００００", ["12800000000", "138000000000", "x13800000000"]),
        (Msg::RedactEmail, "demo+1 @ example.invalid", ["a@b", "@example.invalid", "a@example..invalid"]),
        (Msg::RedactIdCard, "000000 00000000 000x", ["00000000000000", "00000000000000000", "00000000000000000Z"]),
        (Msg::RedactBankCard, "4242424242424242", ["4242424242424243", "0000000000000000", "424242424242"]),
    ] {
        let mut draft = Draft::default();
        match label {
            Msg::RedactPhone => draft.phone = false,
            Msg::RedactEmail => draft.email = false,
            Msg::RedactIdCard => draft.id = false,
            Msg::RedactBankCard => draft.bank_card = false,
            _ => unreachable!(),
        }
        let all = Draft::default().validate().unwrap();
        let disabled = draft.validate().unwrap();
        assert_eq!(all.labels(value), [label]);
        assert!(disabled.labels(value).is_empty());
        for miss in misses {
            assert!(!all.labels(miss).contains(&label));
        }
    }
}

#[test]
fn adjacent_grouped_mobiles_survive_single_and_split_ocr_runs() {
    let phones = Draft { phone: true, ..custom() }.validate().unwrap();
    let mail_only = Draft { email: true, ..custom() }.validate().unwrap();
    let left = TextBox::new("138 0000 0000", Rect::new(2., 2., 64., 10.));
    let right = TextBox::new("１３９ ００００ ００００", Rect::new(70., 2., 64., 10.));
    for run in [&left, &right] {
        assert_eq!(phones.labels(&run.text), [Msg::RedactPhone]);
    }
    let joined = TextBox::new(format!("{} {}", left.text, right.text), left.rect.union(&right.rect));
    for boxes in [vec![right, left], vec![joined]] {
        let regions = phones.regions(&boxes, 136, 14).unwrap();
        assert_eq!(regions, [Region { left: 0, top: 0, right: 136, bottom: 14, labels: vec![Msg::RedactPhone] }]);
        assert!(mail_only.regions(&boxes, 136, 14).unwrap().is_empty());
    }
    // Never search for an 11-digit substring inside a longer unbroken number.
    assert!(phones.labels("1380000000013900000000").is_empty());
    assert!(phones.labels("128 0000 0000 129 0000 0000").is_empty());
}

#[test]
fn joined_runs_clip_outward_separate_columns_and_do_not_store_the_text() {
    let rules = Draft { keywords: "Example".into(), ..Draft::default() }.validate().unwrap();
    let boxes = [
        TextBox::new("other", Rect::new(78., 0., 10., 8.)),
        TextBox::new("example.invalid", Rect::new(18., 0., 34.25, 8.)),
        TextBox::new("demo@", Rect::new(-0.5, 0., 16., 8.)),
        TextBox::new("00000000000000000X", Rect::new(32.5, 21., 80., 10.)),
    ];
    let regions = rules.regions(&boxes, 90, 30).unwrap();
    assert_eq!(regions.len(), 2);
    assert_eq!(
        regions[0],
        Region { left: 0, top: 0, right: 55, bottom: 10, labels: vec![Msg::RedactEmail, Msg::HistoryMaskKeyword] }
    );
    assert_eq!(regions[1], Region { left: 30, top: 19, right: 90, bottom: 30, labels: vec![Msg::RedactIdCard] });
    assert!(!format!("{regions:?}").contains("demo"));
}

#[test]
fn invalid_boxes_fail_the_scan_instead_of_losing_a_hit() {
    let rules = Draft::default().validate().unwrap();
    for rect in [Rect::new(1., 1., 0., 4.), Rect::new(9., 9., 3., 3.), Rect::new(f64::NAN, 1., 4., 4.)] {
        let boxes = [TextBox::new("sample@example.invalid", rect)];
        assert_eq!(rules.regions(&boxes, 8, 8), Err(Error::Recognition));
    }
    assert!(rules.regions(&[], 8, 8).unwrap().is_empty());
}
