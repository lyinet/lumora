use super::*;
use crate::annotate::{Document, Effect, Input, LayerAction, Style, Tool};
use crate::{Rect, Size};
use Arrangement::*;

fn drawing() -> (Editor, Vec<AnnotationId>) {
    let mut doc = Document::new(Size::new(200., 180.));
    let style = Style::default();
    let a = doc.add(Shape::Rect { rect: Rect::new(10., 90., 10., 20.), rounded: true }, style);
    doc.add(Shape::Step { center: Point::new(160., 160.) }, style);
    let b = doc.add(Shape::Ellipse { rect: Rect::new(30., 10., 20., 10.) }, style);
    let c = doc.add(Shape::Line { start: Point::new(90., 40.), end: Point::new(120., 70.) }, style);
    (Editor::with_document(doc), vec![c, b, a, b])
}

#[test]
fn every_coordinate_and_unchecked_layer_matches_through_undo_redo() {
    for (op, x, y) in [
        (Left, [10., 10., 10.], [90., 10., 40.]),
        (CenterX, [60., 55., 50.], [90., 10., 40.]),
        (Right, [110., 100., 90.], [90., 10., 40.]),
        (Top, [10., 30., 90.], [10., 10., 10.]),
        (CenterY, [10., 30., 90.], [50., 55., 45.]),
        (Bottom, [10., 30., 90.], [90., 100., 80.]),
        (SpaceX, [10., 45., 90.], [90., 10., 40.]),
        (SpaceY, [10., 30., 90.], [90., 10., 40.]),
        (Snap, [8., 32., 88.], [88., 8., 40.]),
    ] {
        let (mut ed, ids) = drawing();
        if op == SpaceY {
            ed.doc.update(ids[0], |a| a.shape = a.shape.translated(0., 9.));
        }
        ed.select(Some(ed.doc.items()[1].id));
        let before = ed.doc.items().to_vec();
        let history = ed.doc.history().undo_len();
        let mut expected = before.clone();
        for (i, index) in [0, 2, 3].into_iter().enumerate() {
            let a = &mut expected[index];
            let p = a.shape.bounds(&a.style).origin;
            a.shape = a.shape.translated(x[i] - p.x, y[i] - p.y);
        }
        let action = LayerAction::Arrange(op, ids);
        assert_eq!(ed.edit_layer(action.clone()), Ok(Effect::Redraw), "{op:?}");
        assert_eq!(ed.doc.items(), expected, "{op:?}");
        assert_eq!(ed.edit_layer(action), Ok(Effect::None));
        assert_eq!(ed.doc.history().undo_len(), history + 1);
        assert_eq!(ed.selected(), Some(before[1].id));
        ed.undo();
        assert_eq!(ed.doc.items(), before);
        ed.redo();
        assert_eq!(ed.doc.items(), expected);
    }
}

#[test]
fn zero_width_and_height_count_and_fractional_gaps_are_not_rounded_to_grid() {
    let (mut ed, ids) = drawing();
    let id = ed.doc.add(Shape::Line { start: Point::new(151., 0.), end: Point::new(151., 20.) }, Style::default());
    ed.set_grid(true, 16);
    ed.edit_layer(LayerAction::Arrange(Right, vec![id, ids[1]])).unwrap();
    assert_eq!(anchor(ed.doc.get(ids[1]).unwrap()).x, 131.);
    ed.undo();
    let line = ed.doc.add(Shape::Line { start: Point::new(5., -4.), end: Point::new(10., -4.) }, Style::default());
    ed.edit_layer(LayerAction::Arrange(Top, vec![id, line])).unwrap();
    assert_eq!(anchor(ed.doc.get(id).unwrap()).y, -4.);
    ed.undo();
    let mut all = ids.clone();
    all.push(id);
    ed.edit_layer(LayerAction::Arrange(SpaceX, all)).unwrap();
    assert_eq!(anchor(ed.doc.get(ids[1]).unwrap()).x, 47.);
    assert_eq!(anchor(ed.doc.get(ids[0]).unwrap()).x, 94.);
    ed.undo();
    ed.edit_layer(LayerAction::Arrange(SpaceX, vec![ids[2], ids[1], id])).unwrap();
    assert_eq!(anchor(ed.doc.get(ids[1]).unwrap()).x, 75.5);
}

#[test]
fn invalid_selections_leave_no_partial_edit() {
    let (mut ed, ids) = drawing();
    let a = ids[2];
    let b = ids[1];
    for (op, selected, error) in [
        (Left, vec![a, a], LayerError::TooFew),
        (SpaceX, vec![a, b], LayerError::TooFew),
        (Snap, vec![], LayerError::TooFew),
        (Snap, vec![a, 999], LayerError::Missing),
        (Snap, vec![a, b], LayerError::Hidden),
        (Left, vec![a, b], LayerError::Locked),
    ] {
        if error == LayerError::Hidden {
            ed.edit_layer(LayerAction::Visible(b, false)).unwrap();
        }
        if error == LayerError::Locked {
            ed.edit_layer(LayerAction::Locked(b, true)).unwrap();
        }
        let before = ed.doc.items().to_vec();
        let revision = ed.doc.revision();
        assert_eq!(ed.edit_layer(LayerAction::Arrange(op, selected)), Err(error));
        assert_eq!(ed.doc.items(), before);
        assert_eq!(ed.doc.revision(), revision);
    }
}

#[test]
fn grid_drag_uses_grab_offset_and_click_does_not_move_or_resize() {
    let mut ed = Editor::new(Size::new(200., 180.));
    assert_eq!(ed.grid(), Grid::default());
    assert!(ed.set_grid(true, 10));
    assert!(!ed.set_grid(false, 0));
    assert!(!ed.set_grid(false, 513));
    ed.set_tool(Tool::Rect);
    let down = |x, y| Input::Down { at: Point::new(x, y), clicks: 1, shift: false };
    let up = |x, y| Input::Up { at: Point::new(x, y), shift: false };
    ed.handle(down(13., 16.));
    ed.handle(up(64., 72.));
    let rect = |ed: &Editor| ed.doc.items()[0].shape.bounds(&ed.doc.items()[0].style);
    assert_eq!(rect(&ed), Rect::new(10., 20., 50., 50.));
    ed.handle(down(60., 70.));
    ed.handle(up(79., 84.));
    assert_eq!(rect(&ed), Rect::new(10., 20., 70., 60.));
    ed.undo();
    ed.set_grid(false, 8);
    ed.handle(down(23., 20.));
    ed.handle(up(26., 23.));
    assert_eq!(rect(&ed).origin, Point::new(13., 23.));
    ed.set_grid(true, 8);
    let n = ed.doc.history().undo_len();
    for x in [26., 13.] {
        ed.handle(down(x, 23.));
        ed.handle(up(x, 23.));
    }
    assert_eq!(ed.doc.history().undo_len(), n);
    ed.handle(down(26., 23.));
    assert!(!ed.set_grid(false, 8));
    ed.handle(up(37., 33.));
    assert_eq!(rect(&ed).origin, Point::new(24., 32.));
    ed.undo();
    assert_eq!(rect(&ed).origin, Point::new(13., 23.));
}
