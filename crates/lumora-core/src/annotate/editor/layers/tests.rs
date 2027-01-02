use super::*;
use crate::annotate::{Document, Input, Key, RedactMode, Shape, Style, Tool};
use crate::{Point, Rect, Size};
use LayerAction::*;

const AT: Point = Point { x: 20., y: 20. };

fn stack() -> (Editor, [AnnotationId; 3]) {
    let mut d = Document::new(Size::new(100., 80.));
    let ids = [
        d.add(Shape::Step { center: AT }, Style::default()),
        d.add(Shape::Redact { rect: Rect::new(10., 10., 30., 30.), mode: RedactMode::Blur }, Style::default()),
        d.add(Shape::Step { center: AT }, Style::default()),
    ];
    (Editor::with_document(d), ids)
}

fn paint(ed: &Editor) -> Vec<AnnotationId> {
    let d = ed.document();
    let mut streamed = Vec::new();
    d.for_each_rendered(|id, ops| {
        assert!(!ops.is_empty());
        assert_eq!(ops, d.render_item(id));
        streamed.push((id, ops.to_vec()));
    });
    assert_eq!(streamed, d.render_all());
    streamed.into_iter().map(|(id, _)| id).collect()
}

#[test]
fn hit_testing_and_both_export_paths_follow_visibility_order_and_lock() {
    let (mut ed, [a, b, c]) = stack();
    assert_eq!(paint(&ed), [a, b, c]);
    assert_eq!(ed.document().hit_test(AT, 0.), Some(c));
    ed.select(Some(c));
    assert_eq!(ed.edit_layer(Visible(c, false)), Ok(Effect::Redraw));
    assert!(ed.document().render_item(c).is_empty());
    assert_eq!(ed.selected(), None);
    assert_eq!(paint(&ed), [a, b]);
    assert_eq!(ed.document().hit_test(AT, 0.), Some(b));
    ed.edit_layer(Locked(b, true)).unwrap();
    assert_eq!(paint(&ed), [a, b]);
    assert_eq!(ed.document().hit_test(AT, 0.), Some(a));
    ed.edit_layer(Visible(b, false)).unwrap();
    assert_eq!(paint(&ed), [a]);
    ed.edit_layer(Visible(c, true)).unwrap();
    ed.edit_layer(Lower(c)).unwrap();
    ed.edit_layer(Lower(c)).unwrap();
    assert_eq!(paint(&ed), [c, a]);
    assert_eq!(ed.document().step_number(c), Some(2));
    assert_eq!(ed.document().hit_test(AT, 0.), Some(a));
    ed.edit_layer(Raise(c)).unwrap();
    assert_eq!(paint(&ed), [a, c]);
    ed.undo();
    assert_eq!(paint(&ed), [c, a]);
    ed.redo();
    assert_eq!(paint(&ed), [a, c]);
}

#[test]
fn lock_blocks_commands_keyboard_and_late_text_commit_even_after_replay() {
    let mut ed = Editor::new(Size::new(100., 80.));
    let size = Size::new(50., 20.);
    ed.commit_text(None, AT, "synthetic", size);
    let id = ed.selected().unwrap();
    ed.edit_layer(Locked(id, true)).unwrap();
    assert_eq!(ed.selected(), None);
    ed.undo();
    ed.select(Some(id));
    ed.redo();
    assert_eq!(ed.selected(), None);
    let before = ed.document().items().to_vec();
    let rev = ed.document().revision();
    ed.select(Some(id));
    ed.set_color(crate::annotate::PALETTE[3]);
    for key in [Key::Nudge(1, 1), Key::Delete, Key::Enter] {
        assert_eq!(ed.handle(Input::Key { key, shift: false }), Effect::None);
    }
    for action in [Rename(id, "ignored".into()), Lower(id), Raise(id), Delete(vec![id])] {
        assert_eq!(ed.edit_layer(action), Err(LayerError::Locked));
    }
    for text in ["", "late edit"] {
        assert_eq!(ed.commit_text(Some(id), AT, text, size), Effect::None);
    }
    assert!(!ed.doc.clear());
    assert!(!ed.doc.update(id, |a| a.shape = Shape::Step { center: AT }));
    assert!(!ed.doc.remove(id));
    assert_eq!(ed.document().items(), before);
    assert_eq!(ed.document().revision(), rev);
    ed.edit_layer(Locked(id, false)).unwrap();
    ed.select(Some(id));
    assert_eq!(ed.delete_selected(), Effect::Redraw);
}

#[test]
fn batch_delete_is_atomic_deduplicated_and_undoable_by_id() {
    let (mut ed, [a, b, c]) = stack();
    ed.edit_layer(Rename(c, "  图层 🖍  ".into())).unwrap();
    ed.edit_layer(Visible(c, false)).unwrap();
    ed.edit_layer(Locked(b, true)).unwrap();
    ed.select(Some(a));
    let before = ed.document().items().to_vec();
    let undo = ed.document().history().undo_len();
    assert_eq!(ed.edit_layer(Delete(vec![a, b, c])), Err(LayerError::Locked));
    assert_eq!(ed.edit_layer(Delete(vec![a, 909])), Err(LayerError::Missing));
    assert_eq!(ed.edit_layer(Delete(vec![])), Ok(Effect::None));
    assert_eq!(ed.document().items(), before);
    assert_eq!(ed.edit_layer(Delete(vec![a, c, a])), Ok(Effect::Redraw));
    assert_eq!(ed.document().history().undo_len(), undo + 1);
    assert_eq!(ed.selected(), None);
    assert_eq!(paint(&ed), [b]);
    ed.undo();
    assert_eq!(ed.document().items(), before);
    assert_eq!(ed.document().get(c).unwrap().layer.name, "图层 🖍");
    ed.redo();
    assert_eq!(paint(&ed), [b]);
}

#[test]
fn boundary_moves_and_invalid_names_do_not_dirty_the_editor() {
    let (mut ed, [a, _, c]) = stack();
    let rev = ed.document().revision();
    for action in [Raise(c), Lower(a), Visible(a, true), Locked(c, false), Rename(c, " ".into())] {
        assert_eq!(ed.edit_layer(action), Ok(Effect::None));
    }
    for name in ["two\nlines".into(), "a\u{2028}b".into(), "字".repeat(LayerState::MAX_NAME + 1)] {
        assert_eq!(ed.edit_layer(Rename(c, name)), Err(LayerError::InvalidName));
    }
    assert_eq!(ed.document().revision(), rev);
    ed.set_tool(Tool::Select);
    ed.handle(Input::Down { at: AT, clicks: 1, shift: false });
    assert_eq!(ed.edit_layer(Locked(c, true)), Err(LayerError::Busy));
    ed.handle(Input::Up { at: AT, shift: false });
    ed.set_tool(Tool::Crop);
    assert_eq!(ed.edit_layer(Visible(c, false)), Err(LayerError::Busy));
}
