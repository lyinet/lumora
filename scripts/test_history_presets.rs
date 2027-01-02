// The window menu, dispatch, open route and template application come from production.
// Substitute only the AppKit shell, file decoding and drawing sync.
use lumora_core::annotate::{AnnotationTemplate, Editor, Effect, Input, Tool};
use lumora_core::geometry::{Point, Size};

struct MockEditorWindow {
    state: MockEditorState,
}
struct MockEditorState {
    editor: RefCell<Editor>,
    text: RefCell<Option<()>>,
    closed: Cell<bool>,
    redraws: Cell<usize>,
}
impl MockEditorState {
    fn sync(&self, _: Option<()>) {
        self.redraws.set(self.redraws.get() + 1);
    }
}
impl App {
    fn open_editor(&self, id: u64) {
        self.editors.borrow_mut().entry(id).or_insert_with(|| MockEditorWindow {
            state: MockEditorState {
                editor: RefCell::new(Editor::new(Size::new(300.0, 200.0))),
                text: RefCell::new(None),
                closed: Cell::new(false),
                redraws: Cell::new(0),
            },
        });
    }

    fn open_image_in_editor(self: &Rc<Self>, path: PathBuf, preset: Option<AnnotationTemplate>) {
        self.opened.borrow_mut().push((path, false));
        self.open_editor_with_template(1, preset);
    }

    fn open_document(self: &Rc<Self>, path: &Path, preset: Option<AnnotationTemplate>) {
        self.opened.borrow_mut().push((path.into(), true));
        self.open_editor_with_template(2, preset);
    }
}

fn click_preset(s: &Rc<State>, index: isize) -> HistoryAction {
    s.preset_menu.selectItemAtIndex(index);
    s.annotate_with_preset();
    assert_eq!(s.preset_menu.indexOfSelectedItem(), 0);
    s.preset_event.take().unwrap()
}

#[test]
fn history_preset_routes_the_checked_row_to_the_editor_without_changing_marks() {
    let png = std::env::temp_dir().join("preset.png");
    let doc = png.with_extension("lumora");
    std::fs::write(&png, b"test image").unwrap();
    std::fs::write(&doc, b"test document").unwrap();
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let app = Rc::new(App::default());
    for (kind, linked, expected, id) in [
        (ItemKind::Screenshot, false, &png, 1),
        (ItemKind::Screenshot, true, &doc, 2),
        (ItemKind::Document, false, &doc, 2),
    ] {
        let mut data = rows(&(0..=PAGE).map(|i| MIDNIGHT - 1 - i as u64).collect::<Vec<_>>());
        data[PAGE].path = if kind == ItemKind::Document { doc.clone() } else { png.clone() };
        data[PAGE].kind = kind;
        data[PAGE].document = linked.then(|| doc.clone());
        let data = Rc::new(data);
        app.history.borrow_mut().snapshot = data.clone();
        w.set_snapshot(data, 0, 0);
        s.search.borrow_mut().set_selected(PAGE, true);
        for lang in Language::ALL {
            set_language(lang);
            w.relabel();
            let labels = [Msg::HistoryAnnotateWith, Msg::TemplateArrow, Msg::TemplateBox, Msg::TemplateHighlighter];
            assert_eq!(*s.preset_menu.items.borrow(), labels.map(tr));
            assert_eq!(*s.preset_menu.help.borrow(), tr(Msg::HistoryAnnotateHelp));
            for (i, tool) in [Tool::Arrow, Tool::Rect, Tool::Highlighter].into_iter().enumerate() {
                let event = click_preset(&s, i as isize + 1);
                s.select_all(false);
                app.dispatch_preset(event);
                assert_eq!(app.opened.take(), [(expected.clone(), id == 2)]);
                let editors = app.editors.borrow();
                let mut editor = editors[&id].state.editor.borrow_mut();
                assert_eq!(editor.tool(), tool);
                let n = editor.document().items().len();
                assert_eq!(n, editors[&id].state.redraws.get() - 1);
                let at = Point::new(20.0, 30.0);
                editor.handle(Input::Down { at, clicks: 1, shift: false });
                let at = Point::new(200.0, 120.0);
                editor.handle(Input::Drag { at, shift: false });
                editor.handle(Input::Up { at, shift: false });
                assert_eq!(editor.document().items().len(), n + 1);
                s.search.borrow_mut().set_selected(PAGE, true);
            }
        }
    }
    assert!(app.warnings.borrow().is_empty());
    std::fs::remove_file(png).unwrap();
    std::fs::remove_file(doc).unwrap();
}

#[test]
fn history_preset_protects_in_progress_text_and_crop_and_normal_reopen() {
    let app = Rc::new(App::default());
    let preset = AnnotationTemplate::blue_box();
    app.open_editor_with_template(1, Some(preset));
    app.open_editor_with_template(1, None);
    assert_eq!(app.editors.borrow()[&1].state.editor.borrow().tool(), Tool::Rect);
    app.editors.borrow()[&1].state.text.replace(Some(()));
    app.open_editor_with_template(1, Some(AnnotationTemplate::red_arrow()));
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryAnnotateBusy)]);
    assert_eq!(app.editors.borrow()[&1].state.text.take(), Some(()));
    app.editors.borrow()[&1].state.editor.borrow_mut().set_tool(Tool::Crop);
    app.open_editor_with_template(1, Some(preset));
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryAnnotateBusy)]);
    assert_eq!(app.editors.borrow()[&1].state.editor.borrow().tool(), Tool::Crop);
    assert_eq!(app.editors.borrow()[&1].state.redraws.get(), 1);
}

#[test]
fn history_preset_empty_zero_unchecked_multiple_recording_and_expired_are_inert() {
    for lang in Language::ALL {
        set_language(lang);
        let app = Rc::new(App::default());
        let s = window(HistoryTimeRange::All, &[]);
        let w = HistoryWindow { state: s.clone() };
        let expect = |msg| {
            app.dispatch_preset(click_preset(&s, 1));
            assert_eq!(app.warnings.take(), [tr(msg)]);
            assert!(app.opened.borrow().is_empty());
        };
        expect(Msg::HistoryOverviewNoLibrary);
        let mut data = rows(&[MIDNIGHT - 1, MIDNIGHT - 2]);
        data[0].kind = ItemKind::Recording;
        w.set_snapshot(Rc::new(data), 0, 0);
        expect(Msg::HistoryAnnotateOne);
        s.select_all(true);
        expect(Msg::HistoryAnnotateOne);
        s.search.borrow_mut().set_selected(1, false);
        expect(Msg::HistoryAnnotateRecording);
        s.update_query("absent");
        expect(Msg::HistoryNoFilterMatches);
        s.update_query("");
        NOW.with(|now| now.set(MIDNIGHT - 1));
        s.update_time_range(HistoryTimeRange::Today);
        s.search.borrow_mut().set_selected(1, true);
        NOW.with(|now| now.set(MIDNIGHT));
        expect(Msg::HistoryNoFilterMatches);
        for (loading, i) in [(true, 1), (false, 0), (false, -1), (false, 99)] {
            s.loading.set(loading);
            // A delayed callback may see a cleared or stale menu index.
            s.preset_menu.selected.set(i);
            s.annotate_with_preset();
            assert!(s.preset_event.borrow().is_none());
        }
    }
}

#[test]
fn history_workflow_keyword_copy_preset_and_clear_tags_in_one_window() {
    let (app, s) = tag_window(2, false);
    let png = app.index_path.with_file_name("workflow.png");
    std::fs::write(&png, b"synthetic capture").unwrap();
    let mut row = HistoryItem::new(png.clone(), ItemKind::Screenshot, FileMeta::of(&png).unwrap());
    row.ocr_text = Some("invoice\nTotal 42".into());
    row.tags.insert("review".into());
    row.source = history::CaptureSource::from_window(String::new(), "設計".into()).unwrap().for_image(&png);
    let mut data = app.history.borrow().snapshot.as_ref().clone();
    data[0] = row;
    {
        let shared = app.history.borrow().index.clone();
        let mut guard = shared.lock().unwrap();
        guard.index.as_mut().unwrap().items = data.clone();
        guard.revision = 2;
    }
    app.history_loaded((data, 2));
    set_language(Language::En);
    app.relabel_history();
    s.update_query("REVIEW 設計 total");
    assert_eq!(s.count.stringValue(), "1 item");
    s.copy_visible_text();
    let copy = s.visible_text_event.take().unwrap();
    choose_organize(&s, Msg::HistoryInvertSelection);
    app.dispatch_preset(click_preset(&s, 2));
    assert_eq!(app.opened.take(), [(png.clone(), false)]);
    assert_eq!(app.editors.borrow()[&1].state.editor.borrow().tool(), Tool::Rect);
    s.tags.confirm_delete.set(true);
    choose_organize(&s, Msg::HistoryClearCheckedTags);
    app.dispatch_tag(s.tag_event.take().unwrap());
    finish_work();
    deliver(&app, 0);
    assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryNoMatches));
    assert!(s.search.borrow().selected().is_empty());
    assert!(s.selection_bar.hidden.get() && !s.empty_reset.hidden.get());
    assert_eq!(s.count.stringValue(), "0 items");
    set_language(Language::ZhHant);
    app.relabel_history();
    assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryNoMatches));
    app.dispatch_checked_copy(copy);
    finish_work();
    deliver(&app, 0);
    assert_eq!(WRITES.with(|w| w.take()), ["invoice\nTotal 42"]);
    assert_eq!(app.notices.borrow().last().unwrap().0, tr(Msg::HistoryVisibleTextCopied));
    s.show_all_captures();
    assert_eq!(s.search.borrow().len(), 2);
    assert!(s.search.borrow().get(0).unwrap().tags.is_empty());
    assert_eq!(std::fs::read(&png).unwrap(), b"synthetic capture");
    std::fs::remove_file(png).unwrap();
    finish_tag_test(&app);
}
