//! Events flowing from UI components to the app.

use std::rc::Rc;

use lumora_core::geometry::Rect;
use lumora_core::selection::Target;
use lumora_core::settings::Settings;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGImage;

/// A display image grabbed before the overlay appears, so the selection is
/// made on (and cropped from) a frozen frame.
pub struct FrozenDisplay {
    /// `CGDirectDisplayID`.
    pub id: u32,
    /// Global Quartz frame in points.
    pub frame: Rect,
    /// Pixels per point of `image`.
    pub scale: f64,
    pub image: CFRetained<CGImage>,
}

impl std::fmt::Debug for FrozenDisplay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrozenDisplay").field("id", &self.id).field("frame", &self.frame).finish_non_exhaustive()
    }
}

/// What the overlay is selecting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayMode {
    /// Screenshot: frozen backdrop, loupe, window picking.
    Capture,
    /// Choose a region to record: live backdrop, red accent, no loupe.
    Record,
    /// Choose a region to read text from (OCR): frozen backdrop, no loupe.
    Text,
    /// Choose a region for scrolling capture: live backdrop, no loupe.
    Scroll,
}

/// Buttons and gestures on a Quick Access card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardAction {
    Copy,
    Share,
    Save,
    Pin,
    Delete,
    /// Clicked the thumbnail: open in the default viewer.
    Open,
    /// "Annotate" button or double-click: open the editor.
    Annotate,
    /// Dropped into another app; the card dismisses itself.
    DraggedOut,
    /// "Make Tutorial" (recordings with a click log).
    Tutorial,
    /// "Subtitles" (recordings): transcribe, or reopen the transcript.
    Subtitles,
    /// "Trim / GIF…" (recordings): open the trim window.
    Trim,
}

/// What the trim window tells the app.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrimAction {
    /// A slider moved: show the frame at this time (seconds).
    Preview(f64),
    /// "Save Trimmed".
    Save(lumora_core::clip::TrimRange),
    /// "Export GIF…" with the window's options.
    ExportGif { range: lumora_core::clip::TrimRange, width: lumora_core::clip::GifWidth, fps: u32 },
    /// Cancel the running export.
    Cancel,
    /// The window closed (the app cancels any export and drops it).
    Closed,
}

/// What the transcript window tells the app. Each carries the transcript
/// with the window's current edits.
#[derive(Debug)]
pub enum TranscriptAction {
    ExportSrt(Box<lumora_core::transcript::Transcript>),
    ExportVtt(Box<lumora_core::transcript::Transcript>),
    CopyChapters(Box<lumora_core::transcript::Transcript>),
    CopySummary(Box<lumora_core::transcript::Transcript>),
    /// Burn the subtitles into a copy of the movie with this style.
    BurnIn(Box<lumora_core::transcript::Transcript>, lumora_core::transcript::burn::SubtitleStyle),
    /// Cancel the running burn-in.
    CancelBurn,
    /// The burn-in style controls changed (the app saves them).
    SubtitleStyle(lumora_core::transcript::burn::SubtitleStyle),
    /// The live subtitle preview wants the movie's frame at this time
    /// (seconds); answer with `TranscriptWindow::set_preview_frame`.
    PreviewFrame(f64),
    /// The window closed (the app saves `.transcript.json` and drops it).
    Closed(Box<lumora_core::transcript::Transcript>),
}

/// What the tutorial window tells the app. Each carries the tutorial with
/// the window's current edits.
#[derive(Debug)]
pub enum TutorialAction {
    ExportMarkdown(Box<lumora_core::tutorial::Tutorial>),
    ExportHtml(Box<lumora_core::tutorial::Tutorial>),
    CopyMarkdown(Box<lumora_core::tutorial::Tutorial>),
    /// The window closed (the app saves `.steps.json` and drops it).
    Closed(Box<lumora_core::tutorial::Tutorial>),
}

/// A flattened editor export, plus the editable state it came from (for
/// the `.lumora` document saved next to it).
pub struct EditorImage {
    pub image: CFRetained<CGImage>,
    /// Pixels per point.
    pub scale: f64,
    /// The annotations (and crop) that `image` flattens.
    pub document: lumora_core::annotate::Document,
    /// The editor's beautify style at export time.
    pub beautify: lumora_core::beautify::BeautifyStyle,
}

impl std::fmt::Debug for EditorImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (w, h) = (CGImage::width(Some(&self.image)), CGImage::height(Some(&self.image)));
        write!(f, "EditorImage({w}×{h} @{}x)", self.scale)
    }
}

/// What the annotation editor tells the app.
#[derive(Debug)]
pub enum EditorAction {
    /// The snapshot prevents stale menu actions from overwriting a newer library.
    StoreTemplates {
        previous: lumora_core::annotate::template::TemplateLibrary,
        updated: lumora_core::annotate::template::TemplateLibrary,
    },
    /// Persist template usage counts and timestamps or the menu sort preference without a save toast.
    StoreTemplateUsage {
        previous: lumora_core::annotate::template::TemplateLibrary,
        updated: lumora_core::annotate::template::TemplateLibrary,
    },
    /// Export the editor's current personal-template snapshot through AppKit.
    ExportTemplates { library: lumora_core::annotate::template::TemplateLibrary },
    /// The capture ID can be reused if the window closes during the file panel.
    ImportTemplates { previous: lumora_core::annotate::template::TemplateLibrary, origin: std::sync::Arc<()> },
    /// ⌘C: the flattened image is already on the clipboard.
    Copied(Box<EditorImage>),
    /// ⌘S: write this over the capture's file.
    Save(Box<EditorImage>),
    ExportReview(lumora_core::annotate::review::Review),
    /// Retain the editor session and revision while reading saved versions.
    AnnotationVersions { origin: std::sync::Arc<()>, revision: u64 },
    /// The window closed. Carries the flattened image if there were
    /// unsaved edits (so the card thumbnail can follow).
    Closed(Option<Box<EditorImage>>),
    /// Run an AI writing task; stream the answer back with
    /// `EditorWindow::ai_delta` / `ai_finished` under `request.request`.
    AiWrite(Box<AiWriteRequest>),
    /// Stop AI request `request` (Stop, Close, or a newer request).
    AiCancel(u64),
    /// "Open AI Settings" in the result sheet.
    OpenAiSettings,
    /// Smart Redact: find sensitive info in the capture and answer with
    /// `EditorWindow::take_redaction` using the same cancellation token.
    SmartRedact(Box<SmartRedactRequest>),
}

/// A smart-redaction request from the editor. The app runs OCR, face
/// detection and (when enabled) the AI check off the main thread.
pub struct SmartRedactRequest {
    /// Unique even if a capture is closed and reopened during detection.
    pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub scope: lumora_core::redact::RedactionScope,
    /// The unannotated capture (detection runs on this).
    pub base: CFRetained<CGImage>,
    /// Pixels per point of `base`.
    pub scale: f64,
}

impl std::fmt::Debug for SmartRedactRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmartRedactRequest").finish_non_exhaustive()
    }
}

/// An AI writing request from the editor. The app reads the key, runs OCR
/// when needed and talks to the provider; the editor only shows the result.
pub struct AiWriteRequest {
    /// Per-editor request id; replies with another id are stale.
    pub request: u64,
    pub kind: lumora_core::ai::AiTaskKind,
    /// The selected text annotation's text (Polish / Translate), if any.
    pub source_text: Option<String>,
    /// The annotations, for step badges and annotation text.
    pub document: lumora_core::annotate::Document,
    /// The unannotated capture (OCR runs on this).
    pub base: CFRetained<CGImage>,
    /// Pixels per point of `base`.
    pub scale: f64,
}

impl std::fmt::Debug for AiWriteRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiWriteRequest")
            .field("request", &self.request)
            .field("kind", &self.kind)
            .field("has_source", &self.source_text.is_some())
            .finish_non_exhaustive()
    }
}

/// What the Capture Text result panel tells the app.
#[derive(Debug)]
pub enum TextResultAction {
    /// Run an AI task on the recognised text; stream the answer back with
    /// `TextResultPanel::ai_delta` / `ai_finished` under `request`.
    Run(TextAiRequest),
    /// Stop request `id` (Stop, Close, or a newer request).
    Cancel(u64),
    /// "Open AI Settings" in the result sheet.
    OpenAiSettings,
    /// The panel closed.
    Closed,
}

/// An AI request from the Capture Text panel. `input` is already prepared
/// ([`lumora_core::ai::ai_input`]): the text, the positioned listing for
/// tables, or the locally indented code.
pub struct TextAiRequest {
    pub request: u64,
    pub kind: lumora_core::ai::AiTaskKind,
    pub input: String,
}

impl std::fmt::Debug for TextAiRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never log the recognised text.
        f.debug_struct("TextAiRequest")
            .field("request", &self.request)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// A thumbnail the history window needs: the app renders it off the main
/// thread (cached on disk under `key`) and answers with
/// `HistoryWindow::set_thumbnail`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThumbRequest {
    pub key: String,
    pub path: std::path::PathBuf,
    pub kind: lumora_core::history::ItemKind,
}

/// What the capture history window tells the app. Paths name an item by
/// its primary file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryAction {
    /// The app owns the settings file and publishes successful edits.
    StoreFilters {
        previous: lumora_core::history::SavedHistoryFilters,
        updated: lumora_core::history::SavedHistoryFilters,
    },
    /// Reopen in the editor (its `.lumora` when there is one); recordings
    /// open in the default player.
    Reopen(std::path::PathBuf),
    LocateOcr(Box<lumora_core::history::ocr_hits::Request>),
    /// One explicitly checked capture, independent of the user's default style.
    AnnotateWith(std::path::PathBuf, lumora_core::annotate::template::AnnotationTemplate),
    ApplyTemplates(
        lumora_core::history::annotation::CheckedAnnotations,
        Option<lumora_core::annotate::AnnotationTemplate>,
    ),
    UndoTemplates,
    AnnotationHint(lumora_core::i18n::Msg),
    RenameScreenshots(lumora_core::history::RenamePlan),
    RenameHint(lumora_core::i18n::Msg),
    UndoRename,
    ProjectWorkspace(Vec<std::path::PathBuf>),
    ScreenshotInbox,
    AuditLibrary,
    UndoAudit,
    InspectMetadata(Option<lumora_core::history::metadata::Selection>),
    AutoTagRules,
    UndoAutoTags,
    WindowTimeline(Option<std::path::PathBuf>),
    PickColors(Option<std::path::PathBuf>),
    WatermarkScreenshots(Option<lumora_core::history::watermark::Selection>),
    CompareScreenshots(Option<lumora_core::history::collage::Selection>),
    StitchScreenshots(Option<lumora_core::history::long_image::Selection>),
    MaskScreenshots(Option<lumora_core::history::mask::Selection>),
    ReviewOcrWords(Option<std::path::PathBuf>),
    ReviewOcrTable(Option<std::path::PathBuf>),
    OcrWorkbench(Option<std::path::PathBuf>),
    TranslateOcr(Option<std::path::PathBuf>),
    FindNearDuplicates,
    CleanupSimilar,
    UndoSimilarCleanup,
    ExtractEntities(Option<lumora_core::history::CheckedOcr>),
    ReplaceCheckedOcr(Option<lumora_core::history::CheckedOcr>),
    UndoOcrReplace,
    CheckIntegrity,
    Copy(std::path::PathBuf),
    CopyText(std::path::PathBuf, isize),
    /// The desired state is explicit so repeated clicks on a stale tile are idempotent.
    SetFavorite {
        path: std::path::PathBuf,
        favorite: bool,
    },
    /// Set one favorite state for checked rows across all pages. An empty
    /// click requests selection guidance and supersedes earlier feedback.
    SetFavorites {
        paths: Vec<std::path::PathBuf>,
        favorite: bool,
    },
    /// Explain an empty batch without queuing a preference write.
    FavoriteHint(lumora_core::i18n::Msg),
    /// Set membership of one tag without replacing the rows' other tags.
    SetTag {
        paths: Vec<std::path::PathBuf>,
        name: String,
        present: bool,
    },
    /// Replace one tag only on checked captures that still carry it.
    ReplaceTag {
        paths: Vec<std::path::PathBuf>,
        from: String,
        to: String,
    },
    /// Confirmed tagged rows only. The writer skips newer versions.
    ClearCheckedTags(lumora_core::history::CheckedTagRemoval),
    EditDetails(lumora_core::history::HistoryDetailsEdit),
    /// Explain an empty or already satisfied batch tag action.
    TagHint(lumora_core::i18n::Msg),
    /// Change the entire library. Merging requires explicit confirmation.
    RenameTag {
        from: String,
        to: String,
        merge: bool,
    },
    /// Remove this tag from all captures after explicit confirmation.
    DeleteTag {
        name: String,
    },
    Share(std::path::PathBuf),
    Reveal(std::path::PathBuf),
    /// Move to the Trash (the app confirms first).
    Delete(std::path::PathBuf),
    /// Eligible checked files in display order, frozen before queuing.
    ExportMany {
        skipped: usize,
        sources: Vec<lumora_core::export::ExportSource>,
    },
    /// Freeze the list and language before this event enters the main queue.
    CopyFavoriteList(lumora_core::history::FavoriteList, lumora_core::i18n::Language),
    /// Both scopes and the language visible when the user clicked Copy Summary.
    CopyOverview(lumora_core::history::HistoryOverview, lumora_core::i18n::Language),
    /// All filtered rows and the language at click time, including unloaded pages.
    CopyFilteredOcr(lumora_core::history::FilteredOcrList, lumora_core::i18n::Language),
    /// Plain OCR text, including unloaded pages. Guard the pasteboard from click time.
    CopyVisibleText(lumora_core::history::FilteredOcrList, isize),
    /// Checked rows in display order, language and pasteboard change count at click time.
    CopySelectedOcr(lumora_core::history::SelectedOcrList, lumora_core::i18n::Language, isize),
    /// Checked rows and the pasteboard change count at click time.
    CopySelectedJson(lumora_core::history::SelectedOcrList, isize),
    /// Same checked snapshot and pasteboard guard as JSON, with full indexed text.
    CopySelectedTsv(lumora_core::history::SelectedOcrList, isize),
    /// Checked rows with full indexed text and the pasteboard change count at click time.
    CopySelectedCsv(lumora_core::history::SelectedOcrList, isize),
    /// Only the checked paths and pasteboard change count at click time.
    CopySelectedPaths(lumora_core::history::SelectedPaths, isize),
    /// Checked screenshots and pasteboard change count at click time. Skip empty text.
    CopyOcrMarkdown(lumora_core::history::CheckedOcr, isize),
    /// Export OCR text from selected rows into one Markdown file.
    ExportOcrMarkdown(lumora_core::history::CheckedOcr),
    /// Checked rows in display order, frozen before opening the save panel.
    ExportSelectedCsv(lumora_core::history::SelectedOcrList),
    /// Same snapshot as CSV, with the checked JSON clipboard schema.
    ExportSelectedJson(lumora_core::history::SelectedOcrList),
    /// Checked rows and the language visible when the user clicked save.
    ExportSelectedMarkdown(lumora_core::history::SelectedOcrList, lumora_core::i18n::Language),
    /// Checked rows in display order with the shared TSV clipboard schema.
    ExportSelectedTsv(lumora_core::history::SelectedOcrList),
    /// Original screenshots and their indexed text and display metadata.
    ExportPackage(lumora_core::export::ScreenshotPackage),
    /// Choose screenshot tags from the full library, independent of checked rows.
    ExportNotes,
    /// Whole-library operations, independent of the current filters and selection.
    LibraryStatistics,
    BackupIndex,
    RestoreIndex,
    ArchiveRules,
    RestoreArchived(lumora_core::history::ArchivePlan),
    /// Move several selected items to the Trash (the app confirms first).
    DeleteMany(Vec<std::path::PathBuf>),
    /// Open the trim / GIF window (recordings).
    Trim(std::path::PathBuf),
    /// Move everything older than the retention setting to the Trash (the
    /// app confirms first).
    TrashExpired,
    /// Review duplicate groups across the whole history.
    FindDuplicates,
    NeedThumbnails(Vec<ThumbRequest>),
    Closed,
}

/// Onboarding panel buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingAction {
    RequestAccess,
    CheckAgain,
    Returned,
    OpenSystemSettings,
    Relaunch,
    Dismiss,
}

/// Everything a UI component can tell the app.
#[derive(Debug)]
pub enum UiEvent {
    OverlayConfirmed {
        mode: OverlayMode,
        target: Target,
    },
    OverlayCancelled {
        mode: OverlayMode,
    },
    Card {
        id: u64,
        action: CardAction,
    },
    /// The card timed out or was swiped away; the app may drop its data.
    CardDismissed(u64),
    PinClosed(u64),
    Editor {
        id: u64,
        action: Box<EditorAction>,
    },
    CountdownFinished,
    CountdownCancelled,
    StopRecording,
    /// Scrolling capture control: Done (or ↩) finishes, Cancel (or Esc)
    /// throws the frames away.
    ScrollCaptureDone,
    ScrollCaptureCancel,
    SettingsChanged(Box<Settings>),
    EditOcrRules,
    /// An editor's beautify panel changed the style ("remember last"): the
    /// app stores it in `Settings::beautify`, saves, and pushes it to the
    /// other open editors. `from` is the editor's capture id.
    BeautifyChanged {
        from: u64,
        style: Box<lumora_core::beautify::BeautifyStyle>,
    },
    /// The Shortcuts tab started/stopped recording a key combo; the app
    /// suspends global hotkeys meanwhile so the combo reaches the field.
    ShortcutRecording(bool),
    Onboarding(u64, OnboardingAction),
    /// The Capture Text result panel.
    TextResult(TextResultAction),
    /// A tutorial window (`id` from `TutorialWindow::show`).
    Tutorial {
        id: u64,
        action: TutorialAction,
    },
    /// A transcript window (`id` from `TranscriptWindow::show`).
    Transcript {
        id: u64,
        action: TranscriptAction,
    },
    /// A trim window (`id` from `TrimWindow::show`).
    Trim {
        id: u64,
        action: TrimAction,
    },
    /// The capture history window.
    History(HistoryAction),
    /// The AI tab needs the stored API key for `provider`; the app reads
    /// the Keychain and answers with `SettingsWindow::set_ai_key`.
    AiKeyRequested(lumora_core::ai::AiProvider),
    /// Store `key` for `provider` in the Keychain; an empty key deletes it.
    /// Errors go back via `SettingsWindow::set_ai_key_error`.
    AiKeySave {
        provider: lumora_core::ai::AiProvider,
        key: lumora_core::ai::Secret,
    },
    /// "Test connection": run `test_connection` off the main thread and
    /// answer with `SettingsWindow::set_ai_test_result(id, …)`. `key` is
    /// the field's current value (it may not be saved yet).
    AiTestConnection {
        id: u64,
        settings: Box<lumora_core::ai::AiSettings>,
        key: lumora_core::ai::Secret,
    },
}

/// Where components send events. The app's implementation queues them and
/// processes them on the next main-queue turn (never re-entrantly).
pub type EventSink = Rc<dyn Fn(UiEvent)>;
