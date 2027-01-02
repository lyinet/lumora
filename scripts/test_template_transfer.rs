// test_history_overview.sh supplies the real import/export methods, origin
// check, alert layout and button dispatch. Only the native shell is simulated.
use super::{set_language, tr, trf, Cell, Language, Msg, NSString, Notice, PathBuf, Rc, RefCell};
use lumora_core::annotate::template::{AnnotationTemplate, ImportCommit, TemplateLibrary, TEMPLATE_FILE};
use std::sync::Arc;

struct App {
    mtm: (),
    home: PathBuf,
    settings_path: Option<PathBuf>,
    editors: RefCell<std::collections::HashMap<u64, Editor>>,
    messages: RefCell<Vec<String>>,
}
struct Editor {
    state: State,
}
struct State {
    window_session: Arc<()>,
    closed: Cell<bool>,
    toolbar: Toolbar,
    error: Cell<Option<Msg>>,
}
#[derive(Default)]
struct Toolbar(RefCell<TemplateLibrary>);
impl Toolbar {
    fn annotation_templates(&self) -> TemplateLibrary {
        self.0.borrow().clone()
    }
}
impl Editor {
    fn new() -> Self {
        Self {
            state: State {
                window_session: Arc::new(()),
                closed: Cell::new(false),
                toolbar: Toolbar::default(),
                error: Cell::new(None),
            },
        }
    }
    fn set_annotation_templates(&self, library: TemplateLibrary) {
        self.state.toolbar.0.replace(library);
    }
    fn show_stale_template_alert(&self) {
        self.state.error.set(Some(Msg::TemplateMenuStaleHint));
    }
    fn show_template_import_failure(&self) {
        self.state.error.set(Some(Msg::TemplateImportFailed));
    }
}
enum ToastKind {
    Success,
    Error,
}
impl App {
    fn notify(&self, notice: Notice, _: Option<String>) {
        let msg = match notice {
            Notice::Success(m) | Notice::Warning(m) | Notice::Error(m) => m,
        };
        self.messages.borrow_mut().push(tr(msg).into());
    }
    fn notify_text(&self, _: ToastKind, title: &str, _: Option<&str>) {
        self.messages.borrow_mut().push(title.into());
    }
}
thread_local! {
    static FILE: RefCell<Option<PathBuf>> = RefCell::new(None);
    static BUTTON: Cell<isize> = Cell::new(1);
    static REVIEW: RefCell<Vec<String>> = RefCell::new(Vec::new());
    static ON_CONFIRM: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
}
fn choose_save_path(_: (), _: &std::path::Path, name: &str, ext: &str) -> Option<PathBuf> {
    assert_eq!((name, ext), ("lumora-annotation-templates.json", "json"));
    FILE.with(|f| f.take())
}
fn choose_file_with_extensions(_: (), extensions: &[&str]) -> Option<PathBuf> {
    assert_eq!(extensions, ["json"]);
    FILE.with(|f| f.take())
}
type MainThreadMarker = ();
struct NSAlert;
impl NSAlert {
    fn new(_: ()) -> Self {
        REVIEW.with(|r| r.borrow_mut().clear());
        Self
    }
    fn setMessageText(&self, text: &NSString) {
        REVIEW.with(|r| r.borrow_mut().push(text.0.clone()));
    }
    fn setInformativeText(&self, text: &NSString) {
        self.setMessageText(text);
    }
    fn addButtonWithTitle(&self, text: &NSString) {
        self.setMessageText(text);
    }
    fn runModal(&self) -> isize {
        if let Some(f) = ON_CONFIRM.with(|f| f.take()) {
            f();
        }
        BUTTON.get()
    }
}

#[test]
fn editor_transfer_empty_cancel_conflicts_and_closed_window() {
    use std::fs;
    for lang in Language::ALL {
        set_language(lang);
        let dir = std::env::temp_dir().join("editor-transfer");
        fs::create_dir(&dir).unwrap();
        let source = dir.join("portable.json");
        let local = dir.join(TEMPLATE_FILE);
        let app = Rc::new(App {
            mtm: (),
            home: dir.clone(),
            settings_path: Some(dir.join("settings.toml")),
            editors: RefCell::new([(1, Editor::new()), (2, Editor::new())].into()),
            messages: RefCell::default(),
        });
        let origin = app.editors.borrow()[&1].state.window_session.clone();
        let saved = || app.editors.borrow()[&1].state.toolbar.annotation_templates();
        let import = |button| {
            FILE.with(|f| f.replace(Some(source.clone())));
            BUTTON.set(button);
            app.import_templates(1, saved(), origin.clone());
        };
        FILE.with(|f| f.replace(Some(source.clone())));
        app.export_templates(saved());
        assert_eq!(app.messages.borrow().last().unwrap(), tr(Msg::TemplateExportEmpty));
        assert!(!source.exists());
        saved().export_json(&source).unwrap();
        import(2);
        assert_eq!(app.messages.borrow().last().unwrap(), tr(Msg::TemplateImportEmpty));
        assert!(!local.exists());
        let mut library = TemplateLibrary::default();
        library.add("Art", AnnotationTemplate::red_arrow());
        library.add("測試 {1}", AnnotationTemplate::blue_box());
        FILE.with(|f| f.replace(Some(source.clone())));
        app.export_templates(library.clone());
        import(1);
        assert!(!local.exists());
        REVIEW.with(|r| assert_eq!(r.borrow()[3], tr(Msg::TemplateConfirm)));
        import(2);
        assert_eq!(saved(), library);
        let before = fs::read(&local).unwrap();
        import(2);
        assert_eq!(fs::read(&local).unwrap(), before);
        REVIEW.with(|r| {
            let list = r.borrow();
            assert_eq!(list[0], tr(Msg::TemplateReview));
            assert!(list[1].contains("Art (2)") && list[1].contains("測試 {1} (2)"));
            assert!(list[1].contains(&trf(Msg::TemplateConflict, &[&"Art"])));
            assert_eq!(list[2..], [tr(Msg::HistoryCancel), tr(Msg::TemplateSkip), tr(Msg::TemplateNumber)]);
        });
        let nested = app.clone();
        ON_CONFIRM.with(|f| {
            f.replace(Some(Box::new(move || {
                nested.editors.borrow_mut().get_mut(&1).unwrap().state.closed.set(true);
            })))
        });
        import(3);
        assert_eq!(fs::read(&local).unwrap(), before);
        app.editors.borrow()[&1].state.closed.set(false);
        import(3);
        assert_eq!(saved().entries().len(), 4);
        assert_eq!(app.editors.borrow()[&2].state.toolbar.annotation_templates(), saved());
        assert_eq!(TemplateLibrary::load(&local, "Mine").unwrap(), saved());
        let before = fs::read(&local).unwrap();
        fs::write(&source, b"bad json").unwrap();
        import(2);
        assert_eq!(app.editors.borrow()[&1].state.error.get(), Some(Msg::TemplateImportFailed));
        FILE.with(|f| f.replace(Some(local.clone())));
        app.export_templates(saved());
        assert_eq!(app.messages.borrow().last().unwrap(), tr(Msg::TemplateExportLocalFile));
        assert_eq!(fs::read(&local).unwrap(), before);
        fs::remove_dir_all(dir).unwrap();
    }
}
