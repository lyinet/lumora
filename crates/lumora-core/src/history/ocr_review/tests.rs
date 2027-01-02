use super::*;
use crate::history::{FileMeta, ItemKind};
use crate::Rect;

fn row(text: &str) -> HistoryItem {
    let meta = FileMeta { created: 1, modified: 1, len: 20 };
    let mut item = HistoryItem::new("virtual-review.png".into(), ItemKind::Screenshot, meta);
    item.ocr_text = Some(text.into());
    item
}

fn scored(value: &str, x: f64, score: f32) -> TextBox {
    let mut run = TextBox::new(value, Rect::new(x, 0., 10., 10.));
    run.confidence = Some(score);
    run
}

#[test]
fn exact_threshold_invalid_scores_and_missing_scores_do_not_flag_normal_words() {
    for score in [CONFIDENCE_THRESHOLD, 1., 2., -1., f32::NAN, f32::INFINITY] {
        assert!(candidates("normal", &[scored("normal", 0., score)]).is_empty());
    }
    assert!(candidates("v2 2027-01-02 café 中文 繁體 A4", &[]).is_empty());
    assert!(matches!(ReviewQueue::new(row("clean"), &[]), Err(Msg::HistoryReviewEmpty)));
    assert!(matches!(ReviewQueue::new(row("\t"), &[]), Err(Msg::HistoryReviewNoText)));
    let mut movie = row("1O2");
    movie.kind = ItemKind::Recording;
    assert!(matches!(ReviewQueue::new(movie, &[]), Err(Msg::HistoryReviewNoText)));
}

#[test]
fn scores_follow_reading_order_and_deduplicate_rule_hits_per_occurrence() {
    let boxes = [scored("h0t", 80., 0.99), scored("tea h0t", 0., 0.33), scored("tea", 40., 0.97)];
    let mut q = ReviewQueue::new(row("tea h0t tea h0t"), &boxes).unwrap();
    assert_eq!(q.progress().total, 3);
    for (value, score) in [("tea", Some(0.33)), ("h0t", Some(0.33)), ("h0t", None)] {
        let word = q.current().unwrap();
        assert_eq!((word.value, word.confidence), (value, score));
        q.decide(Decision::Confirm).unwrap();
    }
    assert!(q.current().is_none());
    assert!(q.into_plan().is_none());
}

#[test]
fn stale_vision_reading_never_overrides_indexed_words() {
    let boxes = [scored("tea old", 0., 0.05)];
    let mut q = ReviewQueue::new(row("tea n3w"), &boxes).unwrap();
    assert_eq!(q.current().unwrap().value, "n3w");
    assert_eq!(q.current().unwrap().confidence, None);
    q.decide(Decision::Correct("new".into())).unwrap();
    assert_eq!(q.into_plan().unwrap().rows()[0].result.as_deref(), Some("tea new"));
}

#[test]
fn cjk_join_and_overlapping_scores_give_one_word_with_lowest_confidence() {
    let boxes = [scored("漢", 0., 0.7), scored("字", 20., 0.1)];
    let q = ReviewQueue::new(row("漢字"), &boxes).unwrap();
    assert_eq!(q.progress().total, 1);
    let word = q.current().unwrap();
    assert_eq!((word.value, word.confidence), ("漢字", Some(0.1)));
}

#[test]
fn unicode_edits_keep_offsets_progress_and_all_unmodified_separators() {
    let mut q = ReviewQueue::new(row("🙂 票�，\r\n1O2\t1O2! w0rd □ 末"), &[]).unwrap();
    let word = q.current().unwrap();
    assert_eq!((word.before, word.value), ("🙂 ", "票�"));
    q.decide(Decision::Correct("发票号".into())).unwrap();
    q.decide(Decision::Ignore).unwrap();
    let word = q.current().unwrap();
    assert_eq!((word.before, word.value, word.after), ("🙂 发票号，\r\n1O2\t", "1O2", "! w0rd □ 末"));
    q.decide(Decision::Correct("2".into())).unwrap();
    q.decide(Decision::Confirm).unwrap();
    q.decide(Decision::AcceptRemaining).unwrap();
    assert_eq!(q.progress(), Progress { total: 5, confirmed: 2, corrected: 2, ignored: 1 });
    assert!(q.current().is_none());
    assert_eq!(q.decide(Decision::Confirm), Err(Msg::HistoryReviewEmpty));
    let plan = q.into_plan().unwrap();
    assert_eq!(plan.hits(), 2);
    assert_eq!(plan.rows()[0].result.as_deref(), Some("🙂 发票号，\r\n1O2\t2! w0rd □ 末"));
}

#[test]
fn invalid_edits_do_not_consume_the_word_or_discard_prior_corrections() {
    let mut q = ReviewQueue::new(row("w0rd 1O2"), &[]).unwrap();
    q.decide(Decision::Correct("word".into())).unwrap();
    for bad in ["", " ", "1O2", "a\nb", "\0", "\t", "a\u{2028}b", &"字".repeat(257)] {
        assert_eq!(q.decide(Decision::Correct(bad.into())), Err(Msg::HistoryReviewInvalid));
        assert_eq!(q.progress().done(), 1);
        assert_eq!(q.current().unwrap().before, "word ");
    }
    assert!(q.into_plan().is_none());
}

#[test]
fn index_limit_counts_scalars_without_silent_truncation() {
    let text = format!("1O2 {}", "字".repeat(OCR_TEXT_MAX_CHARS - 4));
    let mut q = ReviewQueue::new(row(&text), &[]).unwrap();
    assert_eq!(q.decide(Decision::Correct("1234".into())), Err(Msg::HistoryOcrReplaceLarge));
    assert_eq!(q.progress().done(), 0);
    q.decide(Decision::Correct("一〇二".into())).unwrap();
    let plan = q.into_plan().unwrap();
    assert_eq!(plan.rows()[0].result.as_ref().unwrap().chars().count(), OCR_TEXT_MAX_CHARS);
}

#[test]
fn bulk_accept_counts_every_remaining_word_and_needs_no_write() {
    let mut q = ReviewQueue::new(row("1O2 1O2 1O2 1O2"), &[]).unwrap();
    q.decide(Decision::Ignore).unwrap();
    q.decide(Decision::AcceptRemaining).unwrap();
    assert_eq!(q.progress(), Progress { total: 4, ignored: 1, confirmed: 3, corrected: 0 });
    assert!(q.into_plan().is_none());
}

#[test]
fn consecutive_misreads_are_reviewable_without_flagging_suffixes_or_clean_numbers() {
    let text = "A4 he11o 2027 2OO1 v12 12kg 12abc34";
    let words: Vec<_> = candidates(text, &[]).into_iter().map(|word| &text[word.span]).collect();
    assert_eq!(words, ["he11o", "2OO1"]);
}
