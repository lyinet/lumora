use super::*;
use crate::history::{FileMeta, Filter, HistorySearch, ItemKind, OCR_TEXT_MAX_CHARS};
use std::rc::Rc;

fn request(text: &str, query: &str) -> Option<Request> {
    let mut item = HistoryItem::new("metadata.png".into(), ItemKind::Screenshot, FileMeta::default());
    item.ocr_text = Some(text.to_owned());
    let path = item.path.clone();
    HistorySearch::new(Rc::new(vec![item]), Filter::All, query).ocr_request(&path)
}

fn run(text: &str, x: f64, y: f64, width: f64) -> TextBox {
    TextBox::new(text, Rect::new(x, y, width, 10.))
}

#[test]
fn successful_branches_only_and_order_across_paragraphs() {
    let boxes = [
        run("Beta", 5., 90., 40.),
        run("False", 150., 10., 40.),
        run("Beta", 80., 10., 30.),
        run("First", 20., 10., 40.),
    ];
    let text = assemble(&boxes);
    assert_eq!(text, "First Beta False\n\nBeta");
    let plan = request(&text, "metadata AND FIRST OR beta OR false AND absent OR BETA").unwrap();
    assert!(!format!("{plan:?}").contains("metadata"));
    let mut hits = plan.locate(&boxes, 200, 100).unwrap();
    assert_eq!(
        hits.ordered(),
        &[
            Hit { chars: 0..5, rect: boxes[3].rect, fragments: vec![boxes[3].rect] },
            Hit { chars: 6..10, rect: boxes[2].rect, fragments: vec![boxes[2].rect] },
            Hit { chars: 18..22, rect: boxes[0].rect, fragments: vec![boxes[0].rect] },
        ]
    );
    assert_eq!(hits.position(), (1, 3));
    hits.advance(false);
    assert_eq!(hits.position(), (3, 3));
    assert_eq!(hits.current().rect, boxes[0].rect);
    hits.advance(true);
    assert_eq!(hits.position(), (1, 3));
    hits.advance(true);
    assert_eq!(hits.current().chars, 6..10);
    assert!(request(&text, "metadata OR false AND absent").is_none());
    assert!(request(&text, "").is_none());
}

#[test]
fn mixed_case_expansions_emoji_overlaps_and_adjacent_occurrences() {
    let boxes = [run("🙂İabababa图图", 0., 0., 110.)];
    let hits = request(&assemble(&boxes), "aba OR i OR 图 OR aba").unwrap().locate(&boxes, 110, 10).unwrap();
    let ranges = hits.ordered().iter().map(|h| h.chars.clone()).collect::<Vec<_>>();
    assert_eq!(ranges, [1..2, 2..5, 4..7, 6..9, 9..10, 10..11]);
    assert!(hits.ordered().windows(2).all(|pair| pair[0].rect.min_x() < pair[1].rect.min_x()));
    assert_eq!(hits.ordered().last().unwrap().rect.max_x(), 110.);
}

#[test]
fn cjk_matches_cross_joined_runs_and_clip_to_the_image() {
    let boxes = [run("圖甲", 32., 2., 40.), run("甲截", -10., 2., 40.)];
    let mut hits = request("甲截圖甲", "截圖").unwrap().locate(&boxes, 50, 10).unwrap();
    assert_eq!(hits.current().rect, Rect::new(10., 2., 40., 8.));
    assert_eq!(hits.current().fragments, [Rect::new(10., 2., 20., 8.), Rect::new(32., 2., 18., 8.)]);
    assert_eq!(hits.current().chars, 1..3);
    hits.advance(true);
    assert_eq!(hits.position(), (1, 1));
}

#[test]
fn invalid_boxes_corrected_text_and_non_screenshots_do_not_locate() {
    let plan = request("abc", "abc").unwrap();
    assert!(plan.locate(&[], 50, 20).is_none());
    for b in [
        run("abc", 100., 0., 5.),
        run("abc", f64::NAN, 0., 10.),
        run("abc", 0., 0., 0.),
        run("abc", 0., 0., f64::INFINITY),
        run("abc changed", 0., 0., 15.),
    ] {
        assert!(plan.locate(&[b], 50, 20).is_none());
    }
    for kind in [ItemKind::Recording, ItemKind::Document] {
        let mut item = plan.source().clone();
        item.kind = kind;
        let search = HistorySearch::new(Rc::new(vec![item]), Filter::All, "abc");
        assert!(search.ocr_request(&plan.source().path).is_none());
    }
}

#[test]
fn text_only_live_query_and_index_boundary_limit_the_navigable_hits() {
    let mut item = HistoryItem::new("metadata.png".into(), ItemKind::Screenshot, FileMeta::default());
    let text = format!("hit{}hit", "文".repeat(OCR_TEXT_MAX_CHARS - 5));
    item.ocr_text = Some(ocr_excerpt(&text).to_owned());
    let path = item.path.clone();
    let mut search = HistorySearch::new(Rc::new(vec![item]), Filter::All, "metadata hit");
    search.set_text_only(true);
    assert!(search.ocr_request(&path).is_none());
    search.set_query("hit");
    let hits = search.ocr_request(&path).unwrap().locate(&[run(&text, 0., 1., 20000.)], 20000, 20).unwrap();
    assert_eq!(hits.position(), (1, 1));
    assert_eq!(hits.current().chars, 0..3);
}
