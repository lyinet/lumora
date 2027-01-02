use super::*;

fn rule(find: &str, replace: &str) -> Rule {
    Rule { enabled: true, find: find.into(), replace: replace.into() }
}

#[test]
fn draft_edits_order_toggle_and_deletion_are_isolated_until_validated() {
    let mut draft = Draft::default();
    let index = draft.add().unwrap();
    assert!(draft.0[index].enabled);
    assert_eq!(draft.validate(), Err(Error::Invalid(1)));
    draft.0[index] = rule("rn", "m");
    draft.0.push(rule("m", "M"));
    let saved = draft.validate().unwrap();
    draft.move_to(0, 1);
    assert_eq!(draft.validate().unwrap().preview("rn m").unwrap().text, "m M");
    draft.0[0].enabled = false;
    draft.0[1].replace = "π".into();
    assert_eq!(draft.validate().unwrap().preview("rn m").unwrap().text, "π m");
    draft.remove(1);
    assert!(!draft.validate().unwrap().active());
    draft.remove(0);
    assert_eq!(draft.validate().unwrap(), Rules::default());
    assert_eq!(saved.preview("rn m").unwrap().text, "M M");
}

#[test]
fn preview_counts_literal_non_overlapping_matches_and_final_line_differences() {
    let rules = Draft(vec![rule("..", "。"), rule("。", "！"), rule("$1", ""), rule("Z", "ZZ")]).validate().unwrap();
    let source = "  字...\r\n$1\nZ..Z\n尾\n";
    let result = rules.preview(source).unwrap();
    assert_eq!(result.text, "  字！.\r\n\nZZ！ZZ\n尾\n");
    assert_eq!((result.replacements, result.matched_rules, result.changed_lines), (7, 4, 3));
    assert_eq!(
        differences(source, &result.text).collect::<Vec<_>>(),
        [(1, "  字...\r", "  字！.\r"), (2, "$1", ""), (3, "Z..Z", "ZZ！ZZ")]
    );
    assert!(result.can_apply());
    assert!(matches!(rules.preview("z").unwrap().text, Cow::Borrowed("z")));
    assert!(!rules.preview(" $1\n").unwrap().can_apply());
    let cycle = Draft(vec![rule("a", "b"), rule("b", "a")]).validate().unwrap();
    let result = cycle.preview("a").unwrap();
    assert_eq!((result.replacements, result.changed_lines), (2, 0));
    assert!(!result.can_apply());
}

#[test]
fn reject_conflicting_empty_multiline_or_unbounded_rules() {
    for bad in [
        rule("", "x"),
        rule("　", "x"),
        rule("a", "a"),
        rule("a\n", "b"),
        rule("a", "\r"),
        rule("a", &"字".repeat(MAX_FIELD_CHARS + 1)),
    ] {
        assert_eq!(Draft(vec![bad]).validate(), Err(Error::Invalid(1)));
    }
    let mut draft = Draft(vec![rule("a", "b"), rule("A", "b"), rule("a", "c")]);
    draft.0[2].enabled = false;
    assert_eq!(draft.validate(), Err(Error::Duplicate(1, 3)));
    let mut full = Draft((0..MAX_RULES).map(|i| rule(&i.to_string(), "b")).collect());
    assert!(full.validate().is_ok());
    assert_eq!(full.add(), Err(Error::TooMany));
    full.0.push(rule("extra", "b"));
    assert_eq!(full.validate(), Err(Error::TooMany));
    let chain = Draft(vec![rule("a", &"b".repeat(256)), rule("b", &"c".repeat(256))]).validate().unwrap();
    assert_eq!(chain.preview(&"a".repeat(17)), Err(Error::TooLarge));
    assert_eq!(chain.preview(&"c".repeat(MAX_TEXT_BYTES + 1)), Err(Error::TooLarge));
}

#[test]
fn real_file_round_trip_preserves_order_unicode_switches_and_rejects_stale_or_corrupt_writes() {
    let dir = std::env::temp_dir().join(format!("lumora-rule-table-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join(FILE_NAME);
    let old = Rules::load(&path).unwrap();
    assert!(!old.active());
    let mut draft = Draft(vec![rule("0", "Ｏ"), rule("字", ""), rule(" Ｏ", " O")]);
    draft.0[1].enabled = false;
    let edited = draft.validate().unwrap();
    edited.save(&path, &old).unwrap();
    let loaded = Rules::load(&path).unwrap();
    assert_eq!(loaded, edited);
    assert_eq!(loaded.preview("字 0").unwrap().text, "字 O");
    assert_eq!(old.save(&path, &old), Err(Error::Changed));
    assert_eq!(Rules::load(&path).unwrap(), loaded);
    old.save(&path, &loaded).unwrap();
    assert_eq!(Rules::load(&path).unwrap(), old);
    for invalid in [b"{".as_slice(), br#"{"rows":[{"find":"","replace":"x","enabled":true}]}"#] {
        fs::write(&path, invalid).unwrap();
        assert_eq!(edited.save(&path, &old), Err(Error::Unreadable));
        assert_eq!(fs::read(&path).unwrap(), invalid);
    }
    assert!(edited.save(&path.join("blocked"), &old).is_err());
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}
