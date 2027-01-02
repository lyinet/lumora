use super::*;
use crate::annotate::{Editor, Effect, Tool};
use std::fs;

const IMAGE: ImageInfo = ImageInfo { width_px: 640, height_px: 400, scale: 2.0 };
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nsynthetic";

struct Case(PathBuf);
impl Case {
    fn new() -> Self {
        Self(temp_path_for(&std::env::temp_dir().join("version-test.lumora")))
    }

    fn versions(&self) -> Versions {
        Versions::read_for(&self.0, IMAGE, 10, PNG).unwrap().unwrap()
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn snapshot(d: &Document) -> LumoraDoc {
    LumoraDoc::from_editor_state(d, PNG.to_vec(), IMAGE, None, 10)
}

fn drawing() -> Document {
    let mut d = Document::new(IMAGE.size_points());
    let points = vec![Point::new(4., 8.), Point::new(18., 16.)];
    d.add(Shape::Pen { points: points.clone() }, Style::default());
    d.add(Shape::Highlighter { points }, Style { opacity: 40, ..Style::default() });
    d.add(Shape::Step { center: Point::new(40., 20.) }, Style::default());
    d.set_crop(Some(Rect::new(1., 2., 200., 130.)));
    d
}

#[test]
fn repeated_saves_share_original_and_keep_same_second_versions_in_order() {
    let f = Case::new();
    let d = drawing();
    for time in [11, 11, 12] {
        snapshot(&d).save_versioned(&f.0, time).unwrap();
    }
    let raw = fs::read(&f.0).unwrap();
    assert_eq!(raw.windows(PNG.len()).filter(|s| *s == PNG).count(), 1);
    let versions = f.versions();
    let rows: Vec<_> = versions.entries().iter().map(|v| (v.number, v.saved_at)).collect();
    assert_eq!(rows, [(3, Some(12)), (2, Some(11)), (1, Some(11))]);
    let first = &versions.entries()[2];
    assert_eq!((first.layers(), first.strokes(), first.cropped()), (3, 2, true));
    assert_eq!(versions.document(2).unwrap().items(), d.items());
    assert_eq!(read_header(&f.0).unwrap().created_at, 10);
    assert!(versions.document(3).is_err());
}

#[test]
fn legacy_document_becomes_a_recoverable_first_version() {
    let f = Case::new();
    let old = drawing();
    fs::write(&f.0, snapshot(&old).encode()).unwrap();
    assert_eq!(f.versions().entries()[0].saved_at, None);
    snapshot(&Document::new(IMAGE.size_points())).save_versioned(&f.0, 42).unwrap();
    let versions = f.versions();
    assert_eq!(versions.entries()[0].number, 2);
    assert!(versions.document(0).unwrap().is_empty());
    let recovered = versions.document(1).unwrap();
    assert_eq!(recovered.items(), old.items());
    assert_eq!(recovered.crop(), old.crop());
}

#[test]
fn restoration_is_one_undo_step_and_resaving_preserves_the_displaced_version() {
    let f = Case::new();
    let original = drawing();
    snapshot(&original).save_versioned(&f.0, 20).unwrap();
    let mut current = Document::new(IMAGE.size_points());
    let id = current.add(Shape::Step { center: Point::new(80., 30.) }, Style::default());
    snapshot(&current).save_versioned(&f.0, 21).unwrap();
    let mut editor = Editor::with_document(current.clone());
    editor.select(Some(id));
    let old = f.versions().document(1).unwrap();
    assert_eq!(editor.restore_version(&old), Effect::Redraw);
    assert_eq!(editor.selected(), None);
    assert_eq!(editor.document().items(), original.items());
    assert_eq!(editor.document().crop(), original.crop());
    assert_eq!(editor.document().step_number(3), Some(1));
    assert_eq!(editor.restore_version(&old), Effect::None);
    assert_eq!(editor.undo(), Effect::Redraw);
    assert_eq!(editor.document().items(), current.items());
    assert_eq!(editor.document().crop(), None);
    assert_eq!(editor.undo(), Effect::Redraw);
    assert!(editor.document().is_empty());
    editor.redo();
    editor.redo();
    assert_eq!(editor.document().items(), original.items());
    snapshot(editor.document()).save_versioned(&f.0, 22).unwrap();
    let versions = f.versions();
    assert_eq!(versions.entries().len(), 3);
    assert_eq!(versions.document(1).unwrap().items(), current.items());
    assert_eq!(versions.document(0).unwrap().items(), original.items());
    assert_eq!(read(&f.0).unwrap().png, PNG);
}

#[test]
fn crop_only_restore_undo_and_pending_crop_guard() {
    let cropped = drawing();
    let mut d = cropped.clone();
    d.set_crop(None);
    let mut editor = Editor::with_document(d);
    editor.set_tool(Tool::Crop);
    let rev = editor.document().revision();
    assert_eq!(editor.restore_version(&cropped), Effect::None);
    assert_eq!(editor.document().revision(), rev);
    editor.set_tool(Tool::Select);
    assert_eq!(editor.restore_version(&cropped), Effect::Redraw);
    assert_eq!(editor.document().crop(), cropped.crop());
    editor.undo();
    assert!(editor.document().crop().is_none());
    assert_eq!(editor.document().items(), cropped.items());
    assert_eq!(editor.restore_version(&Document::new(Size::new(20., 20.))), Effect::None);
}

#[test]
fn different_original_bad_data_and_oversized_head_leave_the_last_save_intact() {
    let f = Case::new();
    let d = drawing();
    snapshot(&d).save_versioned(&f.0, 30).unwrap();
    let before = fs::read(&f.0).unwrap();
    for case in 0..4 {
        let mut other = snapshot(&d);
        match case {
            0 => other.png.push(1),
            1 => other.header.created_at += 1,
            2 => other.header.image.scale = 1.,
            _ => other.header.annotations[1].id = other.header.annotations[0].id,
        }
        assert!(other.save_versioned(&f.0, 31).is_err());
    }
    assert!(matches!(snapshot(&d).save_with_limit(&f.0, 31, 10), Err(DocError::HeaderTooLarge(_))));
    assert_eq!(fs::read(&f.0).unwrap(), before);
    fs::write(&f.0, b"broken document").unwrap();
    assert!(snapshot(&d).save_versioned(&f.0, 32).is_err());
    assert_eq!(fs::read(&f.0).unwrap(), b"broken document");
}

#[test]
fn bounded_history_keeps_latest_and_stable_numbers_without_clipping_layers() {
    let f = Case::new();
    let d = Document::new(IMAGE.size_points());
    for n in 1..=MAX_VERSIONS + 3 {
        snapshot(&d).save_versioned(&f.0, n as u64).unwrap();
    }
    let list = f.versions();
    assert_eq!(list.entries().len(), MAX_VERSIONS);
    assert_eq!(list.entries().last().unwrap().number, 4);
    let mut mark = snapshot(&drawing());
    mark.header.versions = Some(VersionHistory { number: 36, saved_at: 50, earlier: vec![] });
    let budget = serde_json::to_vec(&mark.header).unwrap().len();
    mark.save_with_limit(&f.0, 50, budget).unwrap();
    let list = f.versions();
    assert_eq!(list.entries().len(), 1);
    assert_eq!(list.entries()[0].number, (MAX_VERSIONS + 4) as u64);
    assert_eq!(list.document(0).unwrap().items(), drawing().items());
}

#[test]
fn malformed_older_version_cannot_be_restored_or_break_sequence_validation() {
    let f = Case::new();
    let d = drawing();
    snapshot(&d).save_versioned(&f.0, 11).unwrap();
    snapshot(&d).save_versioned(&f.0, 12).unwrap();
    let mut doc = read(&f.0).unwrap();
    let old = &mut doc.header.versions.as_mut().unwrap().earlier[0];
    old.annotations[0].id = old.annotations[1].id;
    let list = doc.header.clone().into_versions();
    assert!(list.document(1).is_err());
    assert_eq!(list.document(0).unwrap().items(), d.items());
    doc.header.versions.as_mut().unwrap().number = 0;
    assert!(matches!(LumoraDoc::decode(&doc.encode()), Err(DocError::Invalid(_))));
}

#[test]
fn layer_metadata_reopens_restores_and_resaves_without_changing_original_or_legacy_defaults() {
    use crate::annotate::{LayerAction::*, LayerState};
    let f = Case::new();
    let d = drawing();
    let old = snapshot(&d);
    assert!(!serde_json::to_string(&old.header).unwrap().contains("\"layer\""));
    let legacy = LumoraDoc::decode(&old.encode()).unwrap().to_document().unwrap();
    assert!(legacy.items().iter().all(|a| a.layer == LayerState::default()));
    old.save_versioned(&f.0, 10).unwrap();
    let (a, b, c) = (d.items()[0].id, d.items()[1].id, d.items()[2].id);
    let mut editor = Editor::with_document(legacy);
    for change in [Raise(a), Rename(a, "Ink · 画笔".into()), Visible(b, false), Locked(c, true)] {
        assert_eq!(editor.edit_layer(change), Ok(Effect::Redraw));
    }
    snapshot(editor.document()).save_versioned(&f.0, 11).unwrap();
    let saved = crate::lumora_doc::read(&f.0).unwrap();
    assert_eq!(saved.png, PNG);
    let reopened = saved.to_document().unwrap();
    assert_eq!(reopened.items(), editor.document().items());
    assert_eq!(reopened.render_all(), editor.document().render_all());
    assert_eq!(reopened.get(a).unwrap().layer.name, "Ink · 画笔");
    assert_eq!(reopened.items()[0].id, b);
    let versions = f.versions();
    let current = &versions.entries()[0];
    assert_eq!((current.layers(), current.hidden_layers(), current.locked_layers()), (3, 1, 1));
    let mut editor = Editor::with_document(reopened.clone());
    assert_eq!(editor.restore_version(&versions.document(1).unwrap()), Effect::Redraw);
    assert_eq!(editor.document().items(), d.items());
    editor.undo();
    assert_eq!(editor.document().items(), reopened.items());
    editor.redo();
    snapshot(editor.document()).save_versioned(&f.0, 12).unwrap();
    let list = f.versions();
    assert_eq!(list.document(1).unwrap().items(), reopened.items());
    assert_eq!(list.document(0).unwrap().items(), d.items());
    let mut invalid = saved;
    invalid.header.annotations[0].layer.name = "broken\nlabel".into();
    assert!(invalid.to_document().is_err());
}
