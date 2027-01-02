// Only the native controls and save panel are scripted. Run the real review
// controller, editor commands, document queue, disk reload and Markdown writer.
use super::*;
use crate::{flush, invoke, Case, Editor, EditorAction, ToolbarAction, REVIEW_OUTPUT};
use lumora_core::i18n::{set_language, Language, LanguagePref};
use std::cell::RefCell;
use std::fs;

#[derive(Default)]
pub(crate) struct Panel {
    input: RefCell<Option<(String, String)>>,
    selected: Cell<Option<usize>>,
    rows: RefCell<Vec<String>>,
    status: RefCell<String>,
}

impl Panel {
    pub(super) fn render(&self, review: &Review, selected: Option<usize>) {
        self.selected.set(selected);
        self.status.replace(summary(review));
        self.rows.replace(
            review.threads().iter().enumerate().map(|(i, t)| format!("{}\n{}", heading(i, t), discussion(t))).collect(),
        );
    }
}

pub(super) fn notice(_: &State, key: Msg) {
    panic!("unexpected warning {key:?}");
}

pub(super) fn input(state: &State, _: bool, draft: &(String, String), invalid: bool) -> Option<(String, String)> {
    // Simulate cancelling the retry prompt. The test must check whether
    // the original input actually reached the document.
    if invalid {
        return None;
    }
    assert!(draft.0.is_empty() && draft.1.is_empty());
    assert!(state.editor.try_borrow_mut().is_ok());
    state.review_panel.input.take()
}

fn exercise() {
    let case = Case::new();
    let state = &case.state;
    let panel = &state.review_panel;
    invoke(&case.app, state, ToolbarAction::Review);
    assert!(state.comments.open.get());
    assert_eq!(panel.selected.get(), None);
    click(state, Point::new(-1., 1.), false);
    click(state, Point::new(14., 27.), false); // cancelled
    assert_eq!(state.editor.borrow().document().revision(), 0);
    panel.input.replace(Some(("".into(), "Check spacing".into())));
    click(state, Point::new(14., 27.), false);
    panel.input.replace(Some(("Lee".into(), "Second".into())));
    click(state, Point::new(14., 27.), true);
    assert_eq!(panel.selected.get(), Some(1));
    act(state, Action::Select(0));
    assert_eq!(panel.selected.get(), Some(0));
    assert_eq!(panel.rows.borrow().len(), 2);
    panel.input.replace(Some(("Sam".into(), "Updated".into())));
    act(state, Action::Reply);
    act(state, Action::ToggleStatus);
    assert_eq!(*panel.status.borrow(), trf(Msg::ReviewCount, &[&1, &1]));
    assert!(panel.rows.borrow()[0].contains("Updated"));
    case.save();
    flush(&case.app);
    let doc = lumora_core::lumora_doc::read(&case.path).unwrap().to_document().unwrap();
    assert!(doc.items().is_empty());
    assert_eq!(doc.review().threads()[0].point(), Point::new(14., 27.));
    assert_eq!(doc.review().threads()[0].comment.author, "");
    assert_eq!(doc.review().threads()[0].replies[0].author, "Sam");
    assert!(doc.review().threads()[0].resolved);
    act(state, Action::Close);
    assert!(!state.comments.open.get());
    state.editor.replace(Editor::with_document(doc));
    invoke(&case.app, state, ToolbarAction::Review);
    let export = || {
        act(state, Action::Export);
        let event = state.review_export.take().unwrap();
        assert!(matches!(event, EditorAction::ExportReview(_)));
        case.app.dispatch(1, event);
    };
    let path = case.path.with_extension("md");
    export();
    flush(&case.app);
    assert!(!path.exists());
    REVIEW_OUTPUT.replace(Some(path.clone()));
    export();
    act(state, Action::ToggleStatus);
    assert!(!state.editor.borrow().document().review().threads()[0].resolved);
    flush(&case.app);
    let md = fs::read_to_string(&path).unwrap();
    fs::remove_file(path).unwrap();
    assert_eq!(case.last_notice(), Msg::ReviewExported);
    assert!(md.contains(&format!("[x] **#1 · {}", tr(Msg::ReviewResolved))));
    assert!(md.contains(&trf(Msg::ReviewPosition, &[&14, &27])));
    assert!(md.contains("Sam** · Updated") && md.contains("Lee** · Second"));
    case.save();
    flush(&case.app);
    let doc = lumora_core::lumora_doc::read(&case.path).unwrap().to_document().unwrap();
    assert!(!doc.review().threads()[0].resolved);
}

#[test]
fn review_round_trip_in_three_languages() {
    for lang in Language::ALL {
        set_language(lang);
        exercise();
    }
}

#[test]
#[ignore = "fresh process with default language"]
fn default_english_entry() {
    assert_eq!(LanguagePref::default(), LanguagePref::English);
    for system in ["zh-Hans", "zh-Hant"] {
        assert_eq!(LanguagePref::default().resolve(&[system]), Language::En);
    }
    assert_eq!(language(), Language::En);
    assert_eq!(tr(Msg::ReviewTitle), "Review Comments");
    assert_eq!(tr(Msg::ReviewExport), "Export Markdown…");
    exercise();
}

#[test]
fn pasted_mixed_line_endings_survive_review_save_reload_and_markdown() {
    for lang in Language::ALL {
        set_language(lang);
        let case = Case::new();
        let state = &case.state;
        invoke(&case.app, state, ToolbarAction::Review);
        let pasted = "First\r第二行\r\n第三行\nLast";
        let normalized = "First\n第二行\n第三行\nLast";
        let reply = "One\rTwo";
        state.review_panel.input.replace(Some((String::new(), pasted.into())));
        click(state, Point::new(8., 9.), false);
        assert_eq!(state.review_panel.selected.get(), Some(0), "multiline pin was rejected");
        state.review_panel.input.replace(Some(("Reviewer".into(), reply.into())));
        act(state, Action::Reply);
        case.save();
        flush(&case.app);
        let reopened = lumora_core::lumora_doc::read(&case.path).unwrap().to_document().unwrap();
        let thread = &reopened.review().threads()[0];
        assert_eq!(thread.comment.text, normalized);
        assert_eq!(thread.replies[0].text, "One\nTwo");
        let markdown = reopened.review().markdown(lang);
        assert!(markdown.contains("First<br>第二行<br>第三行<br>Last"));
        assert!(markdown.contains("Reviewer** · One<br>Two"));
        assert!(!markdown.contains('\r'));
    }
}
