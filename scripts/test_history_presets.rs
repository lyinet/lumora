// The window menu, dispatch, open route and template application come from production.
// Substitute only the AppKit shell, file decoding and drawing sync.
use lumora_core::annotate::{AnnotationTemplate, Editor, Effect, Input, Tool};
use lumora_core::geometry::{Point, Size};

fn make_thumbnail(req: &ThumbRequest, decoder: &Thumbnailer) -> Option<Vec<u8>> {
    assert!(req.path.starts_with(std::env::temp_dir()));
    assert_ne!(req.kind, ItemKind::Recording);
    decoder.file(&req.path).filter(|v| v.as_slice() == PACKAGE_PNG)
}

fn deliver_template_page(app: &Rc<App>) {
    finish_work();
    deliver(app, 0);
}

pub mod mock_batch_templates {
    pub use super::batch_labels::Choice;
    use super::*;
    use history::annotation::{CheckedAnnotations, Report};
    use lumora_core::annotate::template::TemplateLibrary;
    thread_local! {
        pub static ACTION: Cell<Option<Choice>> = const { Cell::new(None) };
        pub static PAGE_LINES: RefCell<Vec<[String; 3]>> = const { RefCell::new(Vec::new()) };
        pub static PICK: Cell<Option<usize>> = const { Cell::new(None) };
        pub static PREVIEW: RefCell<Option<(String, Option<AnnotationTemplate>, Vec<String>)>> = const { RefCell::new(None) };
        pub static RESULT: RefCell<Option<(String, Vec<String>)>> = const { RefCell::new(None) };
    }
    pub fn choose(
        _: (),
        targets: &CheckedAnnotations,
        initial: Option<AnnotationTemplate>,
        saved: &TemplateLibrary,
    ) -> Option<Option<AnnotationTemplate>> {
        let options = batch_labels::choices(saved, targets.assigned());
        PREVIEW.with(|p| {
            p.replace(Some((batch_labels::preview(targets), initial, options.iter().map(|v| v.0.clone()).collect())))
        });
        options.get(PICK.take()?).map(|v| v.1)
    }
    pub fn review(_: (), plan: &history::annotation::TemplatePlan, start: usize, images: &[Option<Vec<u8>>]) -> Choice {
        let end = start + images.len();
        let lines = plan.changes()[start..end]
            .iter()
            .zip(images)
            .enumerate()
            .map(|(i, (change, image))| {
                if change.skip().is_none() {
                    assert_eq!(image.as_deref(), Some(PACKAGE_PNG));
                }
                batch_labels::change_lines(start + i + 1, change)
            })
            .collect();
        PAGE_LINES.with(|v| v.replace(lines));
        ACTION.take().unwrap_or(if end < plan.changes().len() { Choice::Next } else { Choice::Confirm })
    }
    pub fn result(_: (), report: &Report) {
        RESULT.with(|p| p.replace(Some(batch_labels::summary(report))));
    }
}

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
fn history_batch_templates_preview_personal_apply_reopen_and_clear_across_pages() {
    use lumora_core::annotate::template::{TemplateLibrary, TEMPLATE_FILE};
    use mock_batch_templates::{PICK, PREVIEW, RESULT};
    use std::fs;
    for language in Language::ALL {
        set_language(language);
        let (mut app, s) = tag_window(0, false);
        let dir = app.index_path.parent().unwrap().to_path_buf();
        Rc::get_mut(&mut app).unwrap().settings_path = Some(dir.join("virtual.toml"));
        let mut library = TemplateLibrary::default();
        let style = AnnotationTemplate::yellow_highlighter();
        assert!(library.add("my style", style));
        assert!(library.set_default_index(Some(0)));
        library.store(&dir.join(TEMPLATE_FILE)).unwrap();
        let mut data = rows(&(0..=PAGE as u64).rev().collect::<Vec<_>>());
        data[0] = package_item(&dir, "first.png", PAGE as u64);
        data[1].kind = ItemKind::Recording;
        data[1].path = dir.join("clip.mov");
        data[2] = package_item(&dir, "missing.png", PAGE as u64 - 2);
        data[PAGE] = package_item(&dir, "last.png", 0);
        let first = data[0].path.clone();
        let last = data[PAGE].path.clone();
        data[PAGE].document = Some(last.with_extension("lumora"));
        fs::write(last.with_extension("lumora"), b"editable").unwrap();
        app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = data.clone();
        app.history_loaded((data, 2));
        app.history.borrow().index.lock().unwrap().revision = 2;
        for i in [0, 1, 2, PAGE] {
            s.toggle_selection(i, true);
        }
        assert_eq!(s.limit.get(), PAGE);
        let preview = trf(Msg::HistoryBatchPreview, &[&4, &3, &1, &0]);
        app.dispatch_preset(click_preset(&s, 2)); // Cancel the preselected built-in.
        let (text, initial, names) = PREVIEW.with(|p| p.take().unwrap());
        assert_eq!(text, preview);
        assert_eq!(initial, Some(AnnotationTemplate::blue_box()));
        assert!(names[3].contains("my style"));
        assert!(!app.index_path.exists() && WORK.with(|q| q.borrow().is_empty()));
        let event = click_preset(&s, 4);
        s.select_all(false);
        PICK.set(Some(3));
        app.dispatch_preset(event);
        assert_eq!(PREVIEW.with(|p| p.take().unwrap().0), preview);
        deliver_template_page(&app);
        assert!(!app.index_path.exists());
        mock_batch_templates::PAGE_LINES.with(|lines| {
            let lines = lines.borrow();
            assert_eq!(lines.len(), 4);
            assert!(lines[0][1].contains(tr(Msg::HistoryBatchNoStyle)));
            assert!(lines[0][2].contains(tr(Msg::TemplateHighlighter)));
            assert_eq!(lines[1][2], tr(Msg::HistoryBatchRecording));
            assert!(lines[3][0].contains("last.png"));
        });
        fs::remove_file(dir.join("missing.png")).unwrap();
        finish_work();
        assert!(RESULT.with(|r| r.borrow().is_none()));
        deliver(&app, 0);
        let (summary, lines) = RESULT.with(|r| r.take().unwrap());
        assert_eq!(summary, trf(Msg::HistoryBatchSummary, &[&2, &0, &2]));
        assert_eq!(lines.len(), 4);
        for (line, label) in lines.iter().zip([
            Msg::HistoryBatchApplied,
            Msg::HistoryBatchRecording,
            Msg::HistoryBatchMissing,
            Msg::HistoryBatchApplied,
        ]) {
            assert!(line.starts_with(tr(label)));
        }
        let reloaded = HistoryIndex::load(&app.index_path).unwrap();
        for path in [&first, &last] {
            let row = reloaded.get(path).unwrap();
            assert_eq!(row.annotation_template, Some(style));
            assert!(history_labels::metadata(row, String::new()).contains(tr(Msg::TemplateHighlighter)));
            assert_eq!(fs::read(path).unwrap(), PACKAGE_PNG);
            app.dispatch_preset(HistoryAction::Reopen(path.clone()));
        }
        assert_eq!(app.opened.take(), [(first.clone(), false), (last.with_extension("lumora"), true)]);
        for id in [1, 2] {
            assert_eq!(app.editors.borrow()[&id].state.editor.borrow().annotation_template(), Some(style));
        }
        s.toggle_selection(0, true);
        app.dispatch_preset(click_preset(&s, 1));
        assert_eq!(app.editors.borrow()[&1].state.editor.borrow().tool(), Tool::Arrow);
        PICK.set(Some(4));
        app.dispatch_preset(click_preset(&s, 4));
        assert_eq!(PREVIEW.with(|p| p.take().unwrap().2.pop().unwrap()), tr(Msg::HistoryBatchClear));
        deliver_template_page(&app);
        finish_work();
        deliver(&app, 0);
        assert_eq!(RESULT.with(|r| r.take().unwrap().0), trf(Msg::HistoryBatchSummary, &[&1, &0, &0]));
        let saved = HistoryIndex::load(&app.index_path).unwrap();
        assert!(saved.get(&first).unwrap().annotation_template.is_none());
        assert_eq!(saved.get(&last).unwrap().annotation_template, Some(style));
        assert_eq!(TemplateLibrary::load(&dir.join(TEMPLATE_FILE), "test").unwrap(), library);
        assert!(app.warnings.borrow().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn history_batch_templates_conflicts_pending_and_failed_save_do_not_claim_success() {
    use mock_batch_templates::{PICK, RESULT};
    let (app, s) = tag_window(0, true);
    let row = package_item(&app.index_path, "synthetic.png", 1);
    app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = vec![row.clone()];
    app.history_loaded((vec![row.clone()], 1));
    s.select_all(true);
    app.history.borrow_mut().pending_preferences = 1;
    app.dispatch_preset(click_preset(&s, 4));
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryBatchPending)]);
    app.history.borrow_mut().pending_preferences = 0;
    PICK.set(Some(0));
    app.dispatch_preset(click_preset(&s, 4));
    deliver_template_page(&app);
    finish_work();
    deliver(&app, 0);
    let (title, lines) = RESULT.with(|r| r.take().unwrap());
    assert_eq!(title, trf(Msg::HistoryBatchSummary, &[&0, &0, &1]));
    assert!(lines[0].starts_with(tr(Msg::HistoryBatchSaveFailed)));
    assert_eq!(app.history.borrow().snapshot[0], row);
    assert_eq!(app.history.borrow().index.lock().unwrap().revision, 1);
    std::fs::remove_file(row.path).unwrap();
    finish_tag_test(&app);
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
            let labels = [
                Msg::HistoryAnnotateWith,
                Msg::TemplateArrow,
                Msg::TemplateBox,
                Msg::TemplateHighlighter,
                Msg::HistoryBatchTemplates,
                Msg::HistoryBatchUndo,
            ];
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
fn history_preset_empty_zero_unchecked_recording_and_expired_are_inert() {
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
        assert!(matches!(click_preset(&s, 1), HistoryAction::ApplyTemplates(_, Some(_))));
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

#[test]
fn history_batch_templates_page_back_cancel_skip_and_restore_without_selection() {
    use history::annotation::TemplatePlan;
    use mock_batch_templates::{Choice, ACTION, PAGE_LINES, PICK, RESULT};
    use std::fs;
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(0, false);
        let dir = app.index_path.parent().unwrap();
        let mut data: Vec<_> =
            (0..=TemplatePlan::PAGE).map(|i| package_item(dir, &format!("item-{i}.png"), 100 - i as u64)).collect();
        data[0].annotation_template = Some(AnnotationTemplate::red_arrow());
        data[1].annotation_template = Some(AnnotationTemplate::blue_box());
        fs::write(&data[2].path, b"invalid image").unwrap();
        data[2] = HistoryItem::new(data[2].path.clone(), ItemKind::Screenshot, FileMeta::of(&data[2].path).unwrap());
        data[2].created_at = 98;
        let index = HistoryIndex { items: data.clone(), ..Default::default() };
        index.save(&app.index_path).unwrap();
        app.history.borrow().index.lock().unwrap().index = Some(index.clone());
        app.history_loaded((data, 2));
        app.history.borrow().index.lock().unwrap().revision = 2;
        s.select_all(true);
        PICK.set(Some(1));
        app.dispatch_preset(click_preset(&s, 4));
        deliver_template_page(&app);
        let lines = PAGE_LINES.take();
        assert_eq!(lines.len(), TemplatePlan::PAGE);
        assert!(lines[0][1].contains(tr(Msg::TemplateArrow)));
        assert!(lines[0][2].contains(tr(Msg::TemplateBox)));
        assert_eq!(lines[1][2], tr(Msg::HistoryBatchUnchanged));
        assert_eq!(lines[2][2], tr(Msg::HistoryBatchDecode));
        ACTION.set(Some(Choice::Previous));
        deliver_template_page(&app);
        assert_eq!(PAGE_LINES.take().len(), 1);
        ACTION.set(Some(Choice::Cancel));
        deliver_template_page(&app);
        assert_eq!(PAGE_LINES.take(), lines);
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap(), index);
        assert!(WORK.with(|w| w.borrow().is_empty()));
        assert!(!app.history.borrow().reviewing_templates);

        PICK.set(Some(1));
        app.dispatch_preset(click_preset(&s, 4));
        deliver_template_page(&app);
        deliver_template_page(&app);
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap(), index);
        finish_work();
        deliver(&app, 0);
        let changed = TemplatePlan::PAGE - 1;
        let (summary, rows) = RESULT.with(|v| v.take().unwrap());
        assert_eq!(summary, trf(Msg::HistoryBatchSummary, &[&changed, &1, &1]));
        assert!(rows[2].starts_with(tr(Msg::HistoryBatchDecode)));
        assert_eq!(app.history.borrow().last_templates.as_ref().unwrap().changes().len(), changed);
        // Reapplying a matching preset must not consume the previous undo.
        s.select_all(false);
        s.toggle_selection(0, true);
        PICK.set(Some(1));
        app.dispatch_preset(click_preset(&s, 4));
        deliver_template_page(&app);
        finish_work();
        deliver(&app, 0);
        assert_eq!(RESULT.with(|v| v.take().unwrap().0), trf(Msg::HistoryBatchSummary, &[&0, &1, &0]));
        assert_eq!(app.history.borrow().last_templates.as_ref().unwrap().changes().len(), changed);
        s.select_all(false);
        app.dispatch_preset(click_preset(&s, 5));
        ACTION.set(Some(Choice::Cancel));
        deliver_template_page(&app);
        assert!(app.history.borrow().last_templates.is_some());
        assert_ne!(HistoryIndex::load(&app.index_path).unwrap(), index);
        app.dispatch_preset(click_preset(&s, 5));
        deliver_template_page(&app);
        let lines = PAGE_LINES.take();
        assert_eq!(lines.len(), changed);
        assert!(lines[0][2].contains(tr(Msg::TemplateArrow)));
        assert!(lines[1][2].contains(tr(Msg::HistoryBatchNoStyle)));
        finish_work();
        deliver(&app, 0);
        assert_eq!(RESULT.with(|v| v.take().unwrap().0), trf(Msg::HistoryBatchUndoSummary, &[&changed, &0]));
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap(), index);
        assert!(app.history.borrow().last_templates.is_none());
        app.dispatch_preset(click_preset(&s, 5));
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryBatchUndoNone)]);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
#[ignore = "run with --ignored --exact in a fresh process before any language switches"]
fn history_batch_templates_default_english_entry() {
    use lumora_core::i18n::{language, LanguagePref};
    use mock_batch_templates::{PICK, RESULT};
    let pref = LanguagePref::default();
    assert_eq!(pref, LanguagePref::English);
    for system in ["zh-Hans", "zh-Hant"] {
        assert_eq!(pref.resolve(&[system]), Language::En);
    }
    assert_eq!(language(), Language::En);
    let (app, s) = tag_window(0, false);
    let dir = app.index_path.parent().unwrap();
    let data = vec![package_item(dir, "one.png", 2), package_item(dir, "two.png", 1)];
    app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = data.clone();
    app.history_loaded((data.clone(), 2));
    app.history.borrow().index.lock().unwrap().revision = 2;
    s.configure_presets();
    assert_eq!(s.preset_menu.items.borrow()[0], "Annotate with…");
    assert_eq!(s.preset_menu.items.borrow()[4], "Apply Template to Checked Items…");
    assert_eq!(s.preset_menu.items.borrow()[5], "Undo Last Template Batch…");
    s.select_all(true);
    PICK.set(Some(0));
    app.dispatch_preset(click_preset(&s, 4));
    deliver_template_page(&app);
    assert!(!app.index_path.exists());
    finish_work();
    deliver(&app, 0);
    assert_eq!(RESULT.with(|v| v.take().unwrap().0), "Updated · 2   Unchanged · 0   Failed · 0");
    s.select_all(false);
    app.dispatch_preset(click_preset(&s, 5));
    deliver_template_page(&app);
    finish_work();
    deliver(&app, 0);
    assert_eq!(RESULT.with(|v| v.take().unwrap().0), "Restored · 2   Not restored · 0");
    assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, data);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn history_batch_templates_stale_preview_and_queued_write_are_inert() {
    use mock_batch_templates::{PICK, RESULT};
    let (app, s) = tag_window(0, false);
    let dir = app.index_path.parent().unwrap();
    let row = package_item(dir, "synthetic.png", 1);
    app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = vec![row.clone()];
    app.history_loaded((vec![row], 2));
    s.select_all(true);
    for after_preview in [false, true] {
        PICK.set(Some(1));
        app.dispatch_preset(click_preset(&s, 4));
        app.dispatch_preset(click_preset(&s, 5));
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryBatchPending)]);
        if after_preview {
            deliver_template_page(&app);
            assert_eq!(app.history.borrow().pending_preferences, 1);
        }
        app.history.borrow().generation.fetch_add(1, Ordering::SeqCst);
        finish_work();
        deliver(&app, 0);
        assert!(!app.index_path.exists());
        assert!(RESULT.with(|r| r.borrow().is_none()));
        let h = app.history.borrow();
        assert!(!h.reviewing_templates && h.last_templates.is_none());
        assert_eq!(h.pending_preferences, 0);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
