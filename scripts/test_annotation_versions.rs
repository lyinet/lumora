// Standalone fixture compiled by test_annotation_versions.sh. The generated
// production.rs contains the app's real dispatch, save and read callbacks.
use lumora_core::annotate::{Document, Editor, Effect, Shape, Style, Tool};
use lumora_core::beautify::BeautifyStyle;
use lumora_core::geometry::{Point, Rect, Size};
use lumora_core::history::CaptureSource;
use lumora_core::i18n::{set_language, tr, trf, Language, Msg};
use lumora_core::lumora_doc::{self, versions::Versions, ImageInfo, LumoraDoc};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

mod comments;
mod versions;
include!("production.rs");

type CFRetained<T> = Arc<T>;
type CGImage = Vec<u8>;
const ORIGINAL: &[u8] = b"\x89PNG\r\n\x1a\noriginal";
const SIZE: Size = Size { width: 160., height: 120. };

mod lumora_capture {
    pub mod image {
        use super::super::*;
        pub fn pixel_size(_: &CGImage) -> (usize, usize) {
            (320, 240)
        }
        pub fn png_bytes(image: &CGImage, _: f64) -> Result<Vec<u8>, String> {
            Ok(image.clone())
        }
        pub fn write_png(image: &CGImage, file: &std::path::Path, _: f64) -> std::io::Result<()> {
            fs::write(file, image)
        }
    }
    pub mod beautify_render {
        use super::super::*;
        pub fn beautify_for_export(image: Arc<CGImage>, _: &BeautifyStyle, _: f64) -> Arc<CGImage> {
            image
        }
    }
}
mod system {
    pub fn unix_now() -> u64 {
        1_700_000_000
    }
}
mod capture_flow {
    pub fn error_text(e: &std::io::Error) -> String {
        e.to_string()
    }
}
macro_rules! discard_log {
    ($($arg:tt)*) => {{ let _ = format_args!($($arg)*); }};
}
mod log {
    pub(crate) use discard_log as info;
    pub(crate) use discard_log as error;
}

type Work = Box<dyn FnOnce() + Send>;
type Callback = Box<dyn FnOnce(&Rc<App>) + Send>;
thread_local! {
    static WORK: RefCell<VecDeque<Work>> = RefCell::new(VecDeque::new());
    static MAIN: RefCell<VecDeque<Callback>> = RefCell::new(VecDeque::new());
}
struct Queue;
impl Queue {
    fn exec_async(&self, f: impl FnOnce() + Send + 'static) {
        WORK.with(|q| q.borrow_mut().push_back(Box::new(f)));
    }
}
fn on_main(f: impl FnOnce(&Rc<App>) + Send + 'static) {
    MAIN.with(|q| q.borrow_mut().push_back(Box::new(f)));
}
fn flush(app: &Rc<App>) {
    while let Some(work) = WORK.with(|q| q.borrow_mut().pop_front()) {
        work();
    }
    while let Some(callback) = MAIN.with(|q| q.borrow_mut().pop_front()) {
        callback(app);
    }
}

struct State {
    comments: comments::Session,
    review_panel: comments::Panel,
    zoom: Cell<f64>,
    review_export: RefCell<Option<EditorAction>>,
    window_session: Arc<()>,
    closed: Cell<bool>,
    editor: RefCell<Editor>,
    text: RefCell<Option<()>>,
    redact_job: RefCell<Option<()>>,
    ai_request: Cell<u64>,
    syncs: Cell<usize>,
    selections: RefCell<VecDeque<Option<usize>>>,
    choices: RefCell<VecDeque<versions::Choice>>,
    lists: RefCell<Vec<(Vec<String>, usize)>>,
    previews: RefCell<Vec<(String, usize, bool)>>,
    change_during_preview: Cell<bool>,
}
impl State {
    fn set_review_layout(&self, _: bool) {}
    fn draw_chrome(&self) {}
    fn export_review(&self, snapshot: lumora_core::annotate::review::Review) {
        self.review_export.replace(Some(EditorAction::ExportReview(snapshot)));
    }

    fn sync(&self, _: Option<u64>) {
        assert!(self.editor.try_borrow().is_ok());
        comments::sync(self);
        self.syncs.set(self.syncs.get() + 1);
    }
}
struct EditorWindow {
    state: Rc<State>,
}
mod dialog {
    use super::*;
    pub(super) fn pick(state: &State, rows: &[String], selected: usize) -> Option<usize> {
        state.lists.borrow_mut().push((rows.to_vec(), selected));
        state.selections.borrow_mut().pop_front().expect("unexpected version picker")
    }
    pub(super) fn compare(state: &State, row: &str, saved: &Document, matches: bool) -> Result<versions::Choice, Msg> {
        state.previews.borrow_mut().push((row.to_owned(), saved.items().len(), matches));
        if state.change_during_preview.replace(false) {
            state.editor.borrow_mut().undo();
        }
        Ok(state.choices.borrow_mut().pop_front().expect("unexpected comparison"))
    }
}

#[derive(Default)]
struct Settings {
    beautify: BeautifyStyle,
    enabled: bool,
}
impl Settings {
    fn save_folder(&self, home: &std::path::Path) -> PathBuf {
        home.to_owned()
    }

    fn writes_editable_document(&self) -> bool {
        self.enabled
    }
}
struct Editable {
    original: Arc<CGImage>,
    scale: f64,
    png: Option<Arc<Vec<u8>>>,
    created_at: u64,
    document: Option<Document>,
    beautify: Option<BeautifyStyle>,
    from_file: bool,
}
struct CaptureRecord {
    file: PathBuf,
    temp: bool,
    video: bool,
    editable: Option<Editable>,
    source: Option<CaptureSource>,
    frame: Rect,
    image: Option<Arc<CGImage>>,
    scale: f64,
}
enum Notice {
    Success(Msg),
    Warning(Msg),
    Error(Msg),
}
thread_local! {
    static REVIEW_OUTPUT: RefCell<Option<PathBuf>> = RefCell::default();
}
fn choose_save_path(_: (), dir: &std::path::Path, name: &str, ext: &str) -> Option<PathBuf> {
    assert_eq!(dir, std::env::temp_dir());
    assert_eq!(name, tr(Msg::ReviewFile));
    assert_eq!(ext, "md");
    REVIEW_OUTPUT.take()
}

struct App {
    mtm: (),
    home: PathBuf,
    settings: RefCell<Settings>,
    captures: RefCell<HashMap<u64, CaptureRecord>>,
    editors: RefCell<HashMap<u64, EditorWindow>>,
    notices: RefCell<Vec<Msg>>,
}
impl App {
    fn notify(&self, notice: Notice, _: Option<String>) {
        let (Notice::Warning(key) | Notice::Error(key) | Notice::Success(key)) = notice;
        self.notices.borrow_mut().push(key);
    }
    fn history_note(&self, path: PathBuf) {
        assert!(path.is_file());
    }
    fn history_note_with_source(&self, path: PathBuf, _: Option<CaptureSource>) {
        self.history_note(path);
    }
}

struct Case {
    app: Rc<App>,
    state: Rc<State>,
    image: PathBuf,
    path: PathBuf,
}
impl Case {
    fn new() -> Self {
        let image = std::env::temp_dir().join("drawing.png");
        let path = lumora_doc::doc_path_for(&image);
        let state = Rc::new(State {
            comments: Default::default(),
            review_panel: Default::default(),
            zoom: Cell::new(1.),
            review_export: Default::default(),
            window_session: Arc::new(()),
            editor: RefCell::new(Editor::new(SIZE)),
            closed: Cell::new(false),
            text: Default::default(),
            redact_job: Default::default(),
            ai_request: Cell::new(0),
            syncs: Cell::new(0),
            selections: Default::default(),
            choices: Default::default(),
            lists: Default::default(),
            previews: Default::default(),
            change_during_preview: Cell::new(false),
        });
        let record = CaptureRecord {
            file: image.clone(),
            temp: false,
            video: false,
            source: None,
            editable: Some(Editable {
                original: Arc::new(ORIGINAL.to_vec()),
                scale: 2.,
                png: None,
                created_at: 12,
                document: None,
                beautify: None,
                from_file: false,
            }),
            frame: Rect::new(0., 0., 160., 120.),
            image: None,
            scale: 2.,
        };
        let app = Rc::new(App {
            mtm: (),
            home: std::env::temp_dir(),
            settings: RefCell::new(Settings { enabled: true, ..Default::default() }),
            editors: RefCell::new(HashMap::from([(1, EditorWindow { state: state.clone() })])),
            captures: RefCell::new(HashMap::from([(1, record)])),
            notices: Default::default(),
        });
        Self { app, state, image, path }
    }
    fn save(&self) {
        let document = self.state.editor.borrow().document().clone();
        let image = Arc::new(format!("export {}", document.items().len()).into_bytes());
        let event = EditorAction::Save(Box::new(EditorImage {
            document,
            image,
            scale: 2.,
            beautify: BeautifyStyle::default(),
        }));
        self.app.dispatch(1, event);
    }
    fn queue_saves(&self) {
        let job = self.app.doc_job(&self.app.captures.borrow()[&1]).unwrap().with_png(Arc::new(ORIGINAL.to_vec()));
        self.app.spawn_doc_write(job);
        let mut d = Document::new(SIZE);
        d.add(Shape::Pen { points: vec![Point::new(1., 1.), Point::new(30., 16.)] }, Style::default());
        d.set_crop(Some(Rect::new(1., 2., 110., 80.)));
        self.state.editor.replace(Editor::with_document(d.clone()));
        self.save();
        d.add(Shape::Step { center: Point::new(25., 12.) }, Style::default());
        self.state.editor.replace(Editor::with_document(d));
        self.save();
    }
    fn review(&self, selections: &[Option<usize>], choices: Vec<versions::Choice>) {
        self.state.selections.replace(selections.iter().copied().collect());
        self.state.choices.replace(choices.into());
        click(&self.app, &self.state);
        flush(&self.app);
        assert!(self.state.selections.borrow().is_empty() && self.state.choices.borrow().is_empty());
    }
    fn last_notice(&self) -> Msg {
        *self.app.notices.borrow().last().unwrap()
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(&self.image);
    }
}

#[test]
fn toolbar_queued_saves_compare_back_restore_undo_and_resave_in_all_languages() {
    use versions::Choice::*;
    for lang in Language::ALL {
        set_language(lang);
        let case = Case::new();
        case.queue_saves();
        assert!(!case.path.exists());
        case.review(&[Some(0), Some(1)], vec![Back, Restore]);
        let lists = case.state.lists.borrow();
        let rows = &lists[0].0;
        assert_eq!(rows.len(), 3);
        let when = "2023-11-14 22:13:20Z";
        let label = trf(Msg::VersionsRow, &[&2, &when, &1, &1]);
        assert_eq!(rows[1], format!("{label} · {}", tr(Msg::VersionsCropped)));
        assert_eq!(rows[2], trf(Msg::VersionsRow, &[&1, &when, &0, &0]));
        assert_eq!(*case.state.previews.borrow(), [(rows[0].clone(), 2, true), (rows[1].clone(), 1, false)]);
        assert_eq!(case.last_notice(), Msg::VersionsRestored);
        assert_eq!(case.state.syncs.get(), 1);
        assert_eq!(case.state.editor.borrow().document().items().len(), 1);
        assert_eq!(fs::read(&case.image).unwrap(), b"export 2");
        assert_eq!(lumora_doc::read(&case.path).unwrap().header.annotations.len(), 2);
        let mut editor = case.state.editor.borrow_mut();
        assert_eq!(editor.undo(), Effect::Redraw);
        assert_eq!(editor.document().items().len(), 2);
        assert_eq!(editor.redo(), Effect::Redraw);
        drop(editor);
        case.save();
        flush(&case.app);
        let current = lumora_doc::read(&case.path).unwrap();
        assert_eq!(current.png, ORIGINAL);
        let versions = current.header.into_versions();
        assert_eq!(versions.entries().len(), 4);
        assert_eq!(versions.document(0).unwrap().items(), versions.document(2).unwrap().items());
        assert_eq!(versions.document(1).unwrap().items().len(), 2);
        assert_eq!(fs::read(&case.image).unwrap(), b"export 1");
    }
}

#[test]
fn cancellation_matching_state_and_back_keep_editor_and_storage_intact() {
    use versions::Choice::*;
    let case = Case::new();
    case.queue_saves();
    flush(&case.app);
    let bytes = fs::read(&case.path).unwrap();
    let before = case.state.editor.borrow().document().revision();
    case.review(&[Some(2), None], vec![Back]);
    assert_eq!(case.state.lists.borrow()[1].1, 2);
    case.review(&[Some(1)], vec![Cancel]);
    case.review(&[Some(0)], vec![Restore]);
    assert_eq!(case.state.syncs.get(), 0);
    assert_eq!(case.state.editor.borrow().document().revision(), before);
    assert_eq!(fs::read(&case.path).unwrap(), bytes);
}

#[test]
fn stale_session_busy_editor_and_edit_during_preview_cannot_restore() {
    let case = Case::new();
    case.queue_saves();
    flush(&case.app);
    assert!(case.app.editors.borrow()[&1].version_review(&Arc::new(()), 0).is_none());
    case.state.editor.borrow_mut().set_tool(Tool::Crop);
    case.review(&[], vec![]);
    assert_eq!(case.last_notice(), Msg::VersionsBusy);
    case.state.editor.borrow_mut().set_tool(Tool::Select);
    case.state.change_during_preview.set(true);
    case.review(&[Some(2)], vec![versions::Choice::Restore]);
    assert_eq!(case.last_notice(), Msg::VersionsBusy);
    assert_eq!(case.state.editor.borrow().document().items().len(), 1);
    assert_eq!(case.state.syncs.get(), 0);
    assert_eq!(lumora_doc::read(&case.path).unwrap().header.annotations.len(), 2);
}

#[test]
fn disabled_storage_missing_document_mismatched_original_and_closed_editor() {
    let case = Case::new();
    case.app.settings.borrow_mut().enabled = false;
    case.save();
    case.review(&[], vec![]);
    assert_eq!(case.last_notice(), Msg::VersionsNone);
    assert!(!case.path.exists());
    case.app.captures.borrow_mut().get_mut(&1).unwrap().editable.as_mut().unwrap().from_file = true;
    case.save();
    flush(&case.app);
    let mut other = lumora_doc::read(&case.path).unwrap();
    other.png.push(5);
    fs::write(&case.path, other.encode()).unwrap();
    case.review(&[], vec![]);
    assert_eq!(case.last_notice(), Msg::VersionsFailed);
    case.app.notices.borrow_mut().clear();
    click(&case.app, &case.state);
    case.state.closed.set(true);
    flush(&case.app);
    assert!(case.app.notices.borrow().is_empty());
    assert!(case.state.lists.borrow().is_empty());
}

#[test]
fn documentation_uses_live_toolbar_dialog_and_settings_labels() {
    let guide = fs::read_to_string("docs/history-keyboard.md").unwrap();
    let architecture = fs::read_to_string("ARCHITECTURE.md").unwrap();
    for (lang, heading, readme) in [
        (Language::En, "English", Some("README.md")),
        (Language::ZhHans, "简体中文", Some("README.zh-CN.md")),
        (Language::ZhHant, "繁體中文", None),
    ] {
        let label = |key: Msg| format!("**{}**", key.text(lang));
        for key in [Msg::VersionsTitle, Msg::VersionsCompare, Msg::VersionsRestore] {
            assert!(architecture.contains(&label(key)), "{lang:?} {key:?}");
        }
        let check = |section: &str| {
            let settings = format!("**{} → {}**", Msg::SettingsMenu.text(lang), Msg::TabGeneral.text(lang));
            assert!(section.contains(&settings), "{settings}");
            for key in [
                Msg::SaveToDisk,
                Msg::SaveEditableDocument,
                Msg::VersionsTitle,
                Msg::VersionsCompare,
                Msg::VersionsOriginal,
                Msg::VersionsAnnotated,
                Msg::VersionsLegacy,
                Msg::VersionsBack,
                Msg::VersionsRestore,
            ] {
                assert!(section.contains(&label(key)), "{lang:?} {key:?}");
            }
            let limit = lumora_doc::versions::MAX_VERSIONS.to_string();
            let header = format!("{} MiB", lumora_doc::MAX_HEADER_LEN / (1024 * 1024));
            for value in [limit.as_str(), header.as_str(), "UTC", "**⌘Z**", "**⇧⌘Z**", "**⌘S**"] {
                assert!(section.contains(value), "{lang:?} {value}");
            }
        };
        let section = guide.split_once(&format!("## {heading}\n")).unwrap().1;
        check(section.split("\n## ").next().unwrap());
        if let Some(path) = readme {
            let doc = fs::read_to_string(path).unwrap();
            check(doc.split("\n## ").find(|part| part.contains(&label(Msg::VersionsTitle))).unwrap());
        }
    }
}

#[test]
fn failed_version_save_preserves_png_and_reports_only_failure_after_restore() {
    let case = Case::new();
    case.queue_saves();
    flush(&case.app);
    case.review(&[Some(1)], vec![versions::Choice::Restore]);
    assert_eq!(case.last_notice(), Msg::VersionsRestored);
    let previous = fs::read(&case.path).unwrap();
    let mut replacement = LumoraDoc::decode(&previous).unwrap();
    replacement.png.push(42);
    let other = replacement.encode();
    case.app.notices.borrow_mut().clear();
    case.save();
    // A different document arrives after the click but before the job runs.
    fs::write(&case.path, &other).unwrap();
    flush(&case.app);
    assert_eq!(fs::read(&case.path).unwrap(), other);
    assert_eq!(
        (fs::read_to_string(&case.image).unwrap(), case.app.notices.take()),
        ("export 2".to_owned(), vec![Msg::ToastSaveFailed])
    );

    // A retry against the original must still be able to save the restored edit.
    fs::write(&case.path, previous).unwrap();
    case.save();
    flush(&case.app);
    assert_eq!(case.app.notices.take(), [Msg::ToastSaved]);
    assert_eq!(fs::read(&case.image).unwrap(), b"export 1");
    let saved = lumora_doc::read(&case.path).unwrap().header.into_versions();
    assert_eq!(saved.entries().len(), 4);
    assert_eq!(saved.entries()[0].layers(), 1);
}

#[test]
fn failed_version_save_does_not_export_on_dirty_close() {
    let case = Case::new();
    case.queue_saves();
    flush(&case.app);
    case.app.notices.borrow_mut().clear();
    fs::write(&case.path, b"unreadable document").unwrap();
    let img = EditorImage {
        image: Arc::new(b"close export".to_vec()),
        scale: 2.,
        document: Document::new(SIZE),
        beautify: BeautifyStyle::default(),
    };
    case.app.write_annotated(1, img, false);
    flush(&case.app);
    assert_eq!(case.app.notices.take(), [Msg::ToastSaveFailed]);
    assert_eq!(fs::read(&case.path).unwrap(), b"unreadable document");
    assert_eq!(fs::read_to_string(&case.image).unwrap(), "export 2");
}
