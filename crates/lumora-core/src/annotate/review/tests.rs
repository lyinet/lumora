use super::*;
use crate::annotate::{Document, Editor, Effect, Tool};
use crate::lumora_doc::{self, ImageInfo, LumoraDoc};
use std::fs;

const IMAGE: ImageInfo = ImageInfo { width_px: 640, height_px: 400, scale: 2. };
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nsynthetic";

fn snapshot(editor: &Editor) -> LumoraDoc {
    LumoraDoc::from_editor_state(editor.document(), PNG.to_vec(), IMAGE, None, 10)
}

fn post() -> Edit {
    Edit::Pin(Point::new(18.25, 52.), Message::new("", "Look here").unwrap())
}

#[test]
fn review_only_save_reopens_replies_resolves_and_reopens_without_painting() {
    let file = lumora_doc::temp_path_for(&std::env::temp_dir().join("comments.lumora"));
    let mut editor = Editor::new(IMAGE.size_points());
    assert!(editor.document().is_empty());
    assert_eq!(editor.edit_review(post()), Ok(0));
    assert!(!editor.document().is_empty());
    editor.edit_review(Edit::Reply(0, Message::new(" Pat ", "已核对").unwrap())).unwrap();
    editor.edit_review(Edit::Resolve(0, true)).unwrap();
    snapshot(&editor).save_versioned(&file, 11).unwrap();
    let stored = lumora_doc::read(&file).unwrap();
    assert_eq!(stored.png, PNG);
    let mut restored = Editor::with_document(stored.to_document().unwrap());
    assert_eq!(restored.document().review(), editor.document().review());
    assert!(!restored.document().history().can_undo());
    let thread = &restored.document().review().threads()[0];
    assert_eq!(thread.comment.author, "");
    assert_eq!(thread.replies[0].author, "Pat");
    assert!(thread.resolved);
    assert_eq!(restored.edit_review(Edit::Resolve(0, false)), Ok(0));
    snapshot(&restored).save_versioned(&file, 12).unwrap();
    let again = lumora_doc::read(&file).unwrap().to_document().unwrap();
    fs::remove_file(file).unwrap();
    assert_eq!(again.review(), restored.document().review());
    assert!(!again.review().threads()[0].resolved);
    assert!(again.items().is_empty());
}

#[test]
fn undo_redo_and_branch_do_not_disturb_layer_replay_or_crop() {
    let mut editor = Editor::new(IMAGE.size_points());
    editor.edit_review(post()).unwrap();
    editor.edit_review(Edit::Reply(0, Message::new("R", "OK").unwrap())).unwrap();
    editor.edit_review(Edit::Resolve(0, true)).unwrap();
    let expected = editor.document().review().clone();
    for _ in 0..3 {
        assert_eq!(editor.undo(), Effect::Redraw);
    }
    assert!(editor.document().is_empty());
    for _ in 0..3 {
        assert_eq!(editor.redo(), Effect::Redraw);
    }
    assert_eq!(editor.document().review(), &expected);
    let saved = Document::from_parts(IMAGE.size_points(), vec![], Some(Rect::new(50., 60., 40., 50.))).unwrap();
    assert_eq!(editor.restore_version(&saved), Effect::Redraw);
    assert_eq!(editor.document().review(), &expected);
    assert_eq!(editor.undo(), Effect::Redraw);
    editor.undo();
    assert_eq!(editor.edit_review(post()), Ok(1));
    assert_eq!(editor.redo(), Effect::None);
    assert!(!editor.document().review().threads()[0].resolved);
}

#[test]
fn bad_coordinates_empty_messages_and_unknown_targets_cannot_dirty_document() {
    let mut editor = Editor::new(IMAGE.size_points());
    for p in [Point::new(-1., 1.), Point::new(f64::NAN, 2.), Point::new(320., 200.)] {
        assert_eq!(editor.edit_review(Edit::Pin(p, Message::new("", "x").unwrap())), Err(Msg::ReviewInvalid));
    }
    assert!(Message::new("", " \n ").is_err());
    assert!(Message::new("x\ny", "test").is_err());
    assert!(Message::new("", &"a".repeat(4097)).is_err());
    assert_eq!(editor.edit_review(Edit::Reply(3, Message::new("", "x").unwrap())), Err(Msg::ReviewChanged));
    assert_eq!(editor.edit_review(Edit::Resolve(3, false)), Err(Msg::ReviewChanged));
    editor.set_tool(Tool::Crop);
    assert_eq!(editor.edit_review(post()), Err(Msg::ReviewBusy));
    assert_eq!(editor.document().revision(), 0);
    assert!(!editor.document().history().can_undo());
}

#[test]
fn older_headers_omit_review_and_malformed_threads_fail_decode() {
    let mut editor = Editor::new(IMAGE.size_points());
    let legacy = snapshot(&editor);
    assert!(serde_json::to_value(&legacy.header).unwrap().get("review").is_none());
    assert!(LumoraDoc::decode(&legacy.encode()).unwrap().to_document().unwrap().review().is_empty());
    editor.edit_review(post()).unwrap();
    let mut corrupt = snapshot(&editor);
    corrupt.header.review.0[0].at[0] = 500.;
    assert!(LumoraDoc::decode(&corrupt.encode()).is_err());
    assert!(corrupt.to_document().is_err());
}

#[test]
fn localized_markdown_keeps_threads_replies_and_literal_markup_in_order() {
    let mut editor = Editor::new(IMAGE.size_points());
    editor.edit_review(post()).unwrap();
    let text = Message::new("A*B", "<img>\n- [x] **x**").unwrap();
    editor.edit_review(Edit::Reply(0, text)).unwrap();
    editor.edit_review(Edit::Resolve(0, true)).unwrap();
    editor.edit_review(post()).unwrap();
    let review = editor.document().review();
    for language in Language::ALL {
        let md = review.markdown(language);
        assert!(md.starts_with(&format!("# {}", Msg::ReviewTitle.text(language))));
        assert!(md.contains(Msg::ReviewAnonymous.text(language)));
        assert!(md.contains(&format!("[x] **#1 · {}", Msg::ReviewResolved.text(language))));
        assert!(md.contains(&format!("[ ] **#2 · {}", Msg::ReviewOpen.text(language))));
        assert!(md.contains(&review.threads()[0].position(language)));
        assert!(md.contains(r"A\*B** · &lt;img&gt;<br>- \[x\] \*\*x\*\*"));
        assert!(md.find("&lt;img").unwrap() < md.find("#2").unwrap());
    }
}
