# Architecture

Lumora is a Cargo workspace of five crates with a strict dependency
direction. Logic that doesn't need the OS lives in the bottom crate and is
tested on every host; every crate above it is a thin, typed layer over Apple
frameworks.

```
apps/lumora        binary: NSApplication, status item, hidden main menu, hotkeys,
   │               App state, flows (capture, record, OCR, editor, redaction,
   │               tutorial, transcription, AI, history, trim / GIF, burn-in,
   │               scrolling capture)
   │
   ├── crates/lumora-ui        AppKit + Core Animation: overlay, Quick Access, pins,
   │      │                    shutter, countdown, recording HUD, click-ripple overlay,
   │      │                    settings (incl. AI + redaction rows), onboarding,
   │      │                    annotation editor + beautify panel, AI result sheet,
   │      │                    Capture Text panel, tutorial + transcript windows, toasts,
   │      │                    history + trim windows, keystroke HUD, scroll control
   │      │
   ├──────┼── crates/lumora-ai        blocking OpenAI-compatible clients (ureq + rustls):
   │      │                           chat streaming + cancellation, /audio/transcriptions
   │      │                           (multipart), Keychain key store
   │      │
   ├──────┴── crates/lumora-capture   ScreenCaptureKit, ImageIO, AVFoundation (writer,
   │                 │                AVCaptureSession mic, keyframes, audio export),
   │                 │                Vision OCR + faces, Apple Speech, pasteboard,
   │                 │                multi-display stitching, beautify + tutorial renderers,
   │                 │                trim / GIF export, subtitle burn-in, keystroke event tap
   │                 │
   └─────────────────┴── crates/lumora-core   pure Rust: geometry, springs, selection
                                              state machine, snapping, settings, file
                                              names, hotkey parsing, layout, recording FSM,
                                              annotation document + editor FSM, i18n,
                                              OCR text assembly, stitch planning,
                                              beautify model, .lumora document format,
                                              ai (settings, prompts, SSE parsing, errors),
                                              redact, extract, click_log, tutorial,
                                              transcript (+ burn-in layout), cleanup,
                                              history, clip, keystroke, scroll_capture,
                                              share adapter contracts + local lifecycle
```
| Crate | macOS-only? | Tests | What it owns |
|---|---|---|---|
| `lumora-core` | no | 426 unit tests | `history` (capture-history index: scan + template name matcher, versioned `history.json` with migrations, merge/refresh, retention, search/filter, thumbnail keys + pruning, grid layout), `ai` (provider presets, `AiSettings`, prompt building per writing task incl. extract table / code / checklist, SSE/stream parsing, `AiError` with localised messages, settings-form helpers, `KeyStore` trait, local OCR-action results), `redact` (detectors for emails, phones, Chinese ID / bank cards, keys and tokens, IPv4, URL secrets; CJK-aware glyph-width mapping of hits onto OCR boxes; AI-check prompt + parser), `extract` (table / code / checklist recovery from OCR boxes; Markdown, CSV, TSV), `click_log` (`.events.json` sidecar: timing, display → video pixel mapping), `tutorial` (steps from a click log, merge / collapse rules, crop and OCR rects, local titles, AI prompt + tolerant parser, `.steps.json`, Markdown / HTML export, safe relative paths), `transcript` (segments, `.transcript.json`, CJK-aware SRT / WebVTT, chapters and summary with local fallback; `transcript::burn` burn-in layout: ≤2-line cues, sub-cues, flipped y, opacity keyframes), `clip` (`TrimRange`, sidecar time shift, `GifPlan` size estimate), `keystroke` (key code → label, ⌃⌥⇧⌘ order, show-only-shortcuts rule, repeat merging), `cleanup` (stale `$TMPDIR/Lumora` entries), `beautify` (style model, presets, layout, auto-balance), `lumora_doc` (`.lumora` container, DTO layer, schema migrations), `annotate` (paths, shapes, display list, command-pattern document, editor FSM), `i18n` (en + zh-Hans table, language resolution), `ocr` (reading-order assembly), `stitch` (multi-display plans), `scroll_capture` (scrolling-capture stitcher: row-hash offset search, sticky header/footer bands, height cap), `share` (privacy-aware ShareAdapter, S3/R2-compatible store contract, local-file adapter with expiry and revoke), `geometry` (Rect/Point/Size, handles, pixel alignment, Quartz⇄AppKit flip), `spring` (closed-form damped oscillator + retargetable animator), `selection` (overlay interaction FSM), `snap` (window hit-testing, edge snapping), `settings` (serde/TOML model with validation), `filename` (templates, unique paths), `hotkey` (parse/format/Carbon codes/conflicts), `layout` (card stack, pill, loupe, fly transform), `recording` (lifecycle FSM), `color`, `format`, `action` |
| `lumora-capture` | yes (error type and `words` are portable) | 6 (+1 mac) | `content` (SCShareableContent → displays + z-ordered windows), `screenshot` (SCScreenshotManager), `image` (crop, stitch, pixel reads, BGRA buffers for scrolling capture, PNG+DPI via ImageIO), `ocr` (VNRecognizeTextRequest, boxes per run), `faces` (VNDetectFaceRectanglesRequest), `beautify_render` (CoreGraphics background/shadow/frame compositing), `clipboard`, `recorder` (SCStream → AVAssetWriter), `mic` (device list, permission, `AVCaptureSession` path on macOS 14), `tutorial` (`AVAssetImageGenerator` keyframes, ring, crop, OCR hint), `transcribe` (audio export, `SFSpeechRecognizer`), `words` (word → subtitle segment grouping), `clip` (passthrough trim export, `AVAssetImageGenerator` + ImageIO GIF), `burn` (`AVMutableComposition` + `AVVideoCompositionCoreAnimationTool` subtitle burn-in), `keys` (listen-only `CGEventTap`, Input Monitoring permission), `permission` |
| `lumora-ai` | client portable, Keychain macOS-only | 19 | `client` (blocking chat completions over `ureq`, SSE streaming with deltas, cancel flag, connection test, HTTP → `AiError`), `transcribe` (`POST /audio/transcriptions`, 25 MB limit, verbose-JSON segments), `multipart` (form-data builder), `keychain` (`KeyStore` on the macOS Keychain, service `app.lumora.ai`); re-exports `lumora_core::ai` |
| `lumora-ui` | yes (`tokens` is portable) | 3 (tokens) | All windows, views, layers and motion (incl. `editor`, `editor::beautify_panel`, `ai_sheet`, `text_result`, `click_overlay`, `tutorial_window`, `transcript_window`, `history_window`, `trim_window`, `keystroke_hud`, `scroll_hud`, `settings_window::{ai, redact}`, `toast`); emits `UiEvent`s |
| `lumora` (app) | yes | 1 | `App` state, `Command` dispatch, flows (capture, record, OCR, editor, `doc_flow` for `.lumora` save/open, `ai_flow` for Keychain key + Test Connection, `ai_write_flow` for editor AI writing, `redact_flow`, `text_flow` for the Capture Text panel, `tutorial_flow`, `transcribe_flow`, `history_flow`, `clip_flow` for trim / GIF, `subtitle_flow` for burn-in, `scroll_flow` for scrolling capture), Carbon hotkeys, status item, hidden main menu (Edit / Window key equivalents), OS glue |

## Coordinate spaces

Everything in `lumora-core` is **global Quartz space**: points, origin at
the top-left of the primary display, y down — the space ScreenCaptureKit uses
for window and display frames. AppKit's bottom-left space appears only at
the UI edge and is converted with `geometry::flip_y` (an involution, using the
primary display's height). Overlay views are flipped (`isFlipped = YES`,
`geometryFlipped` root layers) so view-local coordinates are simply
`global - screen.origin`.

## Threading

* **Main thread** — all of `App`, all AppKit/Core Animation work. Types are
  `Rc`/`RefCell`; AppKit classes are `MainThreadOnly` and constructed with a
  `MainThreadMarker`.
* **ScreenCaptureKit queues** — `ShareableContent::fetch` and
  `screenshot::capture` call back with `Send` data (`CFRetained<CGImage>` is
  thread-safe); the app hops to main with `app::on_main`, which finds the
  app through a main-thread-local `Weak<App>`.
* **Recorder queue** — `com.lumora.recorder` (serial). SCStream delivers
  screen, audio and microphone buffers there; all `AVAssetWriter` access is
  serialised on it (plus the writer's own completion), which is what makes
  the `SendBox` wrappers sound. `stop()` hops onto the same queue so
  finalisation is ordered after in-flight samples.
* **Capture and editor saves** use the serial `com.lumora.document.saves`
  queue returned by `doc_flow::document_queue`. Initial capture writes,
  later editor exports and version reads observe submission order. A plain
  capture can reuse its encoded PNG in `DocJob::write_queued`.
* **Other background work** includes Vision recognition, face detection,
  AI requests, Keychain reads, tutorial frame rendering, audio export,
  transcription, HTML export and launch-time scratch cleanup. Results
  return through `on_main`.

## Control flow

```
hotkey (Carbon) ─┐
menu item ───────┼──▶ post_command(Command) ──▶ App::dispatch ──▶ flow
UI event ────────┘          (main queue)

UI component ──▶ EventSink ──▶ App event queue ──(next main turn)──▶ App::handle_event
```

UI components never call into the app synchronously: events are queued and
drained on the next main-queue turn, so a component can't be dropped from
inside its own callback.

`App.mode` is a single enum — `Idle`, `Preparing`, `Selecting`, `Countdown`,
`Recording`, `Finishing` — so only one capture/record flow can run, and
every resource of a flow (overlay, countdown, border, stop control,
recorder, timer) is owned by its variant and torn down by dropping it.
Recording additionally drives `lumora_core::recording::RecordingSession`,
which rejects illegal transitions and provides the elapsed time.

### Area capture

1. `ShareableContent::fetch` → displays + windows (z-ordered via
   `CGWindowListCreate`, own process excluded).
2. Freeze: one `SCScreenshotManager` capture per display, in parallel.
3. `OverlayController::show` — one key-capable non-activating panel per
   display at screen-saver level; a single `SelectionMachine` handles input.
4. On confirm: area → crop the frozen frame (pixel-aligned); window →
   desktop-independent window capture; click on desktop → that display.
5. `finish_capture`: name, shutter sound, shutter flight + Quick Access card
   immediately; PNG encode in the background; clipboard (image + file URL)
   when the file exists.

### Window mode and multi-display areas

Capture Window uses `selection::Config::window_only`: a pure click-to-pick
(no rubber band, desktop clicks ignored). Area selections may cross
display edges; `stitch::plan` splits them per frozen display at the
highest backing scale and `image::stitch` composites the pieces in a
`CGBitmapContext` (single-display selections are still a plain crop).
Recording remains one display per `SCStream`.

### Capture Text (OCR)

Same frozen-frame overlay in `OverlayMode::Text` → pixels for the target
(`frozen_image`, stitching if needed) → `ocr::recognize_text` on a
background queue (Vision, accurate, en / zh-Hans / zh-Hant / ja, language
correction) → `lumora_core::ocr::assemble` puts observations in reading
order (CJK runs joined without spaces) → pasteboard + toast with a preview.

Then, unless Settings → Capture → "Show actions panel after Capture Text"
is off, the floating `text_result` panel opens (shown with
`orderFrontRegardless`, never made key until clicked; Esc stops a stream,
then closes):

```
Vision runs (text + boxes) ─▶ text_result panel (main)
   ├─ Copy Text ─────────────▶ pasteboard
   ├─ As Table / As Code / Checklist ─▶ lumora_core::extract (instant, on-device)
   │        └─ AI on ─▶ apps/lumora::text_flow ─▶ background: Keychain read,
   │                    build_request(ExtractTable/ExtractCode/Checklist) ─▶ lumora_ai::complete
   └─ Summarize / Translate (AI only) ─▶ same path
deltas ─▶ on_main (request id) ─▶ ai_sheet hosted by the panel (Copy, Copy as CSV, Stop, Retry)
```

A failed or stopped AI refinement keeps the on-device result. Only the task
kind is logged, never the text.

### Smart redaction

Editor ⌘⇧R → `EditorAction::SmartRedact` → `apps/lumora::redact_flow` on a
background queue: Vision OCR (boxes per run) + face detection →
`lumora_core::redact::detect` (regex-free scanners with checksums: MOD 11-2
for Chinese IDs, Luhn + issuer prefix + keyword / veto context for bank
cards) → `redact::layout` maps each match to a sub-rectangle of its OCR box
using CJK-aware glyph widths → optional AI check (recognised text lines
only, needs AI Writing) → rectangles back on main → one undoable group of
pixelate / blur annotations. With "Redact new screenshots automatically"
on, the local detectors run before copy / save and the redactions stay
editable in the `.lumora` document.
### Annotation editor

```
Quick Access “Annotate” / double-click / “open editor after capture”
   └▶ App::open_editor ─▶ lumora_ui::editor::EditorWindow (one per capture)
          NSEvent ─▶ lumora_core::annotate::Editor (FSM) ─▶ Effect
          Effect ─▶ sync(): document ─▶ display list ─▶ layers / chrome / toolbar
          ⌘C/⌘S/close ─▶ render::flatten (CGBitmapContext) ─▶ UiEvent::Editor
   Save or close with a changed document ─▶ App::write_annotated ─▶ PNG and optional .lumora
```

* **Model** (`lumora-core::annotate`): shapes in document points (y down,
  uncropped image origin); `Document` keeps z-order, crop and an undo
  stack of `Command`s (insert / delete / replace / reorder / crop / atomic
  batch). Live gestures mutate untracked and `record` one command on
  mouse-up, so ⌘Z undoes a whole drag. Step badges number themselves by
  creation order (ids are never reused).
* **One display list, two renderers** (`annotate::render` →
  `editor::render`): ops become `CAShapeLayer`/`CATextLayer`/Core Image
  layers live, and are replayed into a bitmap context for export — the
  saved PNG matches the screen by construction.
* Redaction is Core Image (`CIPixellate` anchored at the region corner,
  `CIGaussianBlur` on a clamped image) over the *base* image, cached per
  rect.

### Beautify

`lumora_core::beautify::BeautifyStyle` (background preset / solid / image,
padding, radius, shadow, window frame, aspect, auto-balance) →
`beautify::layout` computes the canvas and image rect in points →
`lumora_capture::beautify_render` composites it with CoreGraphics for
save / copy / drag-out; `lumora_ui::editor::beautify_panel` (the ✨ panel)
edits the style with a live Core Animation preview. The last style is
persisted in Settings and applied only when enabled.

### Editable documents (`.lumora`)

The container holds magic bytes, a length-prefixed JSON header and one
original PNG. The header stores the current annotation DTOs, crop, optional
beautify style, optional version history and optional review threads. `migrate`
upgrades older schemas. The review uses serde directly. Drawing layers keep
their separate DTOs.

**Review Comments** · **审阅评论** · **審閱留言**

`annotate::review::Review` stores threads in insertion order. Positions use
uncropped image points, measured from the top left. The editor maps pointer
coordinates through `State::to_doc` and back through `to_view`. The sidebar
shows the full original, including areas outside a crop. The active pin draws
last in the chrome overlay. Flattening uses only drawing layers and crop.

`Document::edit_review` advances the document revision and records a
`Step::Review` for undo and redo. `Header.review` defaults to an empty list
and is omitted when empty. Loading validates positions, authors, messages
and limits of 999 pins and 2,048 messages including replies. The live review
survives layer-version restores. `ExportReview` freezes a snapshot and
`Review::export` writes a localized Markdown checklist atomically on the
document queue. A blank author stays empty on disk.

For a new capture, `Settings::writes_editable_document` requires both
**Save to disk** and **Also save an editable .lumora document**.
`App::doc_job` skips temporary captures and recordings. Documents opened
from disk remain editable even when automatic document creation is off.
Capture History prefers the associated document in `App::history_reopen`.
**Open…** and Finder can also open a document directly.

#### Annotation layer management

| Language | Editor toolbar | Visibility | Protection | Name | Batch deletion |
| --- | --- | --- | --- | --- | --- |
| English | **Annotation Layers…** | **Show** / **Hide** | **Lock** / **Unlock** | **Rename…** | **Delete Checked…** → **Delete Layers** |
| 简体中文 | **标注图层…** | **显示** / **隐藏** | **锁定** / **解锁** | **重命名…** | **删除勾选图层…** → **删除图层** |
| 繁體中文 | **標註圖層…** | **顯示** / **隱藏** | **鎖定** / **解鎖** | **重新命名…** | **刪除勾選圖層…** → **刪除圖層** |

`ToolbarAction::Layers` opens `editor::layer_manager::show`. Each page
shows eight objects in reverse paint order. The controller tracks checks
by `AnnotationId` across pages and reorders. It releases editor borrows
before modal input and checks the revision again after confirmation.
`Editor::edit_layer` rejects active gestures and pending crops. A locked
object can change visibility or be unlocked. A delete validates every ID
and removes from the top down in one undoable `Command::Batch`.

`Annotation::layer` holds a single-line name of up to 64 characters,
`hidden` and `locked`. Hidden or locked items cannot be selected on the
canvas. `render_into` clears the live display list for a hidden object,
while `Document::for_each_rendered` skips it during flattening. This also
applies to redactions. Hiding one can expose the underlying pixels.
Visible locked objects still draw. Badge numbers follow creation order.

The optional `AnnotationDto::layer` is shared by the current header and
saved versions. Default values are omitted. Older documents open with
visible, unlocked, unnamed layers. `AnnotationVersion` reports hidden
and locked counts. Restoring a snapshot replaces layer state, order and
crop together. Undo restores the displaced state. Persistence requires
an editable `.lumora` document.

#### Alignment, distribution and grid snapping · 对齐、分布与网格吸附 · 對齊、分佈與格線吸附

- **English** — `LayerAction::Arrange` validates all checked IDs before applying a single `Command::Batch`. Alignment uses geometric bounds, including zero-width or zero-height lines. Distribution sorts by the leading edge, breaks ties in paint order and keeps the first and last objects fixed. The gap equals the space between those two objects minus the combined lengths of the interior objects, divided by the number of gaps. Only changed shapes get replacement commands. The editor’s grid setting never rounds alignment or distribution coordinates.
- **简体中文** — 先核验所有勾选图层的 ID，再用一条批量命令更新位置有变化的形状。对齐使用几何边界，零宽或零高的线段也参与。分布按左边或上边排序，同坐标按绘制顺序处理。固定首尾，扣除中间形状占用的长度后均分间隙。网格设置只在当前编辑器生效，对齐和分布保留精确坐标。
- **繁體中文** — 先核對所有勾選圖層的 ID，再以一個批次命令更新位置有變動的形狀。對齊採用幾何邊界，零寬或零高的線段也會計入。分佈依左邊或上邊排序，同座標依繪製順序處理。固定首尾，扣除中間形狀佔用的長度後均分間距。格線設定僅在目前編輯器生效，對齊與分佈保留精確座標。

#### Annotation versions

| Language | Editor toolbar | Preview | Restore |
| --- | --- | --- | --- |
| English | **Annotation Versions…** | **Compare** | **Restore Version** |
| 简体中文 | **标注版本历史…** | **对比** | **恢复此版本** |
| 繁體中文 | **標註版本記錄…** | **比較** | **還原此版本** |

`DocJob::run` calls `LumoraDoc::save_versioned` for each document write,
including the initial capture, explicit saves and closing a changed
document. `Versions::read_for` checks the original PNG bytes, image geometry,
scale and capture time. A mismatched or unreadable document blocks version
publication. `write_atomic_with` publishes the document after validating
its header. When an editor save includes a document, `App::write_annotated`
exports the PNG only after the document succeeds. A failed document save
leaves the PNG untouched. A later PNG failure cannot roll back the document.

Version numbers increase even for identical saves within a second.
`Header::into_versions` puts the current state first. An older document
without history provides version 1 with an unknown save time. The newest
32 states, including the current one, share the original PNG. The 64 MiB
header budget may shorten the list. An oversized current state fails
without truncating layers.

`ToolbarAction::Versions` sends `EditorAction::AnnotationVersions` with
the window session and document revision. `App::annotation_versions`
loads on the document queue and releases the editor map before
`VersionReview::show` runs on main. Each row reports UTC time when known,
layer count, pen and highlighter strokes, and crop status.
`editor::versions::dialog::compare` displays the original on the left and
`flatten_document` for the selected version on the right. Matching states
offer no restore button. The review rechecks the editor after modal input.
`Editor::restore_version` replaces layers and crop as one `Command::Batch`,
preserving current beautify settings. ⌘Z and ⇧⌘Z operate on the live
editor. Saving the result creates a new version.

简体中文 · 在截图历史中按回车键打开关联文档，点击编辑器工具栏的时钟图标。版本列表按保存顺序从新到旧排列。原图在左，选中版本的标注在右。恢复只替换图层和裁剪，按 ⌘Z 可撤销。每次保存文档都会新增版本，含当前版本最多 32 个，受 64 MiB 文件头上限约束。

繁體中文 · 在截圖歷史中按 Return 開啟關聯文件，按一下編輯器工具列的時鐘圖示。版本清單依儲存順序由新到舊排列。原圖在左，選取版本的標註在右。還原只取代圖層和裁切範圍，按 ⌘Z 可復原。每次儲存文件都會新增版本，含目前版本最多 32 個，受 64 MiB 檔頭上限限制。

### AI writing

```
Settings → AI tab (settings_window::ai) ─▶ UiEvent::AiKeyRequested / AiKeySave / AiTestConnection
   └▶ apps/lumora::ai_flow ─▶ lumora_ai::Keychain · lumora_ai::test_connection (background queue)
Editor ✨ menu / ⌘J ─▶ EditorAction::AiWrite(AiWriteRequest)
   └▶ apps/lumora::ai_write_flow: key + settings check ─▶ background queue:
          Vision OCR (if the task needs it) ─▶ lumora_core::ai::build_request ─▶ lumora_ai::complete
          deltas ─▶ on_main, tagged with the request id ─▶ editor::ai_sheet
```

`lumora_core::ai` is pure (no network, no Keychain): provider presets,
settings, prompts and stream parsing are unit-tested on every host. The API
key lives only in the Keychain (`app.lumora.ai`, account = provider id),
never in `AiSettings`/`settings.toml`, and is never logged. By default only
recognised text and annotation text are sent; the PNG is attached as a data
URL only when "Send screenshot image" is on. Stop sets the request's cancel
flag; a stopped or retried request's late deltas are dropped by id. Insert /
Replace go through the editor's command stack as one undoable edit.

## Localisation

`lumora_core::i18n` defines each `Msg` in English, Simplified Chinese
and Traditional Chinese. Tests check coverage, placeholders, ellipses and
shortcut glyphs. New installs default to English. The saved
`general.language` takes precedence. The optional system mode resolves
`NSLocale.preferredLanguages` through `Language::from_preferred`.

### Recording

overlay (Record mode, live backdrop) → `RecordingBorder` (outside the area)
→ `Countdown` → `StopControl` → *refetch content so our chrome is listed* →
`Recorder::start` with `SCContentFilter(display:excludingWindows: ourWindows)`
→ first complete frame starts the writer session → stop → `finishWriting` →
poster frame via `AVAssetImageGenerator` → Quick Access card.

* **Microphone** — on macOS 15 SC captures the mic; on macOS 14
  `lumora_capture::mic` runs an `AVCaptureSession` on the recorder's sample
  queue, retimed to the host clock with `CMSyncConvertTime`; audio before
  the first video frame is dropped.
* **Click ripples + click log** — `click_overlay::ClickMonitor` (global +
  local mouse-down monitors) feeds one click-through overlay panel per
  display; those panels are deliberately *not* excluded from the
  `SCContentFilter`, so the rings are in the video. The raw clicks become
  `<stem>.events.json` (`lumora_core::click_log`) when the movie finalises.
* **Sidecars** — `.events.json`, `.steps.json`, `<stem>.tutorial/` and
  `.transcript.json` move with the movie on Save (copy + delete across
  volumes) and go to the Trash with it on Delete. At launch,
  `lumora_core::cleanup` removes `$TMPDIR/Lumora` entries untouched for
  7 days (never when that folder overlaps the save folder).

### Capture history

**Screenshot Metadata Inspector…** · **截图元数据检查器…** · **截圖中繼資料檢查器…**

`HistoryAction::InspectMetadata` carries one checked PNG identity and its
matching capture fields. Off the main thread, `history::metadata` reads the
bounded original and `image::validate_screenshot_png` checks the static
pixel stream one row at a time. Inspection counts embedded fields without
displaying private text or EXIF payloads. The two size previews use the
same bytes and PNG chunk rules as the export. The stripped copy keeps
IHDR, IDAT, IEND, indexed PLTE and tRNS. APNG is rejected. The save worker
stages the selected copy before taking the index lock. `Staged::publish_copy`
rechecks the source and exclusively links the copy without registering it
or writing history.

简体中文 · 检查器仅接受一张勾选的静态 PNG。后台通过文件身份核对来源，逐行检查像素流。预览与导出共用同一份已读字节和筛选规则。剥离副本保留像素、必需调色板和透明度。发布前复核来源与目标，独占创建副本，不登记到历史索引。

繁體中文 · 檢查器只接受一張勾選的靜態 PNG。背景工作依檔案識別資訊核對來源，逐列檢查像素串流。預覽與匯出共用相同的已讀位元組與篩選規則。移除中繼資料後保留像素、必要的調色盤與透明度。發布前再次核對來源與目的地，以獨佔方式建立副本，不登錄至歷史索引。

**Screenshot Library Audit…** · **截图库智能巡检台…** · **截圖庫智慧巡檢臺…**

`HistoryAction::AuditLibrary` takes an index snapshot. The worker releases the
index lock before `history::audit::Report::scan` inspects active screenshots.
`integrity::missing` requires a reachable parent. `duplicates::exact_buckets`
checks equal-size candidates by content before OCR similarity grouping.
The report counts broken references, untagged screenshots, extra copies and
files of at least 10 MiB. It also totals duplicate groups and large-file bytes.
Favorites and group keepers cannot be archived here.

`history_window::audit` retains checkbox state across groups and six-row pages.
`Report::queue` merges repeated archive requests. Each confirmation dispatches
one `Queue::apply_next` through the preference queue. It rechecks the reviewed
row, files and any duplicate keeper, then uses `checked_edit::persist` for an
atomic index update. A successful write advances the snapshot revision and
adds a session receipt. `HistoryAction::UndoAudit` restores the last entry via
`Receipt::undo`. A conflict preserves the receipt. Neither direction writes
image or document files.

简体中文 · 巡检在锁外检查未归档截图的索引快照，按失效引用、未标注、完全重复、超大文件（至少 10 MiB）分组，并统计重复组数和超大文件总大小。失效判断要求上级目录可访问，查重在 OCR 相似度合并之前核对文件字节。收藏项和保留副本受归档保护。报告每页六项，跨页和分组保留勾选，合并同图归档请求。每次确认只提交一项，复核索引、文件和保留副本后原子写入。成功才更新快照和本次运行的撤销记录。撤销冲突保留记录，原图和文档不变。

繁體中文 · 巡檢在釋放鎖定後檢查未封存截圖的索引快照，依失效參照、未標註、完全重複、超大檔案（至少 10 MiB）分組，並統計重複群組數與超大檔案總大小。判定檔案遺失前須確認上層目錄可存取，查重在 OCR 相似度合併前核對檔案位元組。最愛項目和保留副本受到封存保護。報告每頁六項，跨頁和群組保留勾選，合併同圖封存要求。每次確認只提交一項，再次核對索引、檔案與保留副本後以原子方式寫入。成功後才更新快照與本次執行的復原記錄。復原衝突時保留記錄，原圖和文件維持不變。

**Screenshot Inbox…** · **截图收件箱…** · **截圖收件匣…**

`HistoryAction::ScreenshotInbox` opens `history_flow::inbox` against the
displayed revision. `history::inbox::Inbox` takes eligible screenshots from
the entire index, ordered by descending capture time then path. A favorite,
archive flag, tag or project link removes a row from consideration. The app
decodes one preview off the main thread and drops callbacks from closed
windows. Each step advances the cursor. Undo pops a step, including a skip
or a newly staged project. Nothing is persisted until Save.

`Inbox::save` merges the reviewed changes into the live index, checks for
ambiguous or stale targets and verifies project identity for project edits.
`checked_edit::persist` rechecks source files before atomic publication.
Unrelated OCR changes survive. Skips have no persistent marker. Archiving
changes the index flag and leaves the PNG and its editable document in place.

**Metadata inspection status** · **元数据检查进度** · **中繼資料檢查進度**

`HistoryItem::current_source` associates a recorded app and window title
with a file identity. `history::long_image::read_png` checks identity around
a bounded read. Neither operation inventories embedded PNG metadata. The
inspector, export preview and stripping workflow are pending.
See the [QA checklist](docs/inbox-metadata-qa.md) for the acceptance criteria.

**Project Workspace…** · **项目工作区…** · **專案工作區…**

`HistoryIndex.projects` stores IDs, names, pin and archive flags.
`HistoryItem.project_ids` is a set so a screenshot can be reused across projects
without copying media or double-counting within a project. All three project
fields, including `last_project_id`, default safely in older indexes.
`Workspace` freezes checked screenshots from the filtered grid and builds views
from the complete index. Each view sorts by descending capture time then path
and sums indexed screenshot bytes. Archived projects retain their members.

`history_flow::projects` checks the window generation and displayed revision.
The preference queue commits the staged catalog and links together through
`checked_edit::persist`. It preserves concurrent OCR changes. Deletion removes
only the project and its links. Rescans retain links through PNG/document
transitions. Cleanup undo filters out deleted IDs, and the allocation counter
prevents their reuse. Backup merge remaps IDs by case-insensitive project name
and preserves local flags. Replace loads the source catalog.

[Project and review QA](docs/projects-review-qa.md)

```
⌥⇧H / status menu ─▶ apps/lumora::history_flow::show_history ─▶ lumora_ui::history_window
background (utility): history::scan_folder(save folder, NameMatcher(template))
   ─▶ HistoryIndex::refresh (keeps OCR text / dimensions of unchanged files,
      re-stats entries outside the folder) ─▶ PNG IHDR / .lumora header /
      AVAssetTrack dimensions ─▶ history.json (atomic) ─▶ on_main: set_items
window asks for thumbnails ─▶ background: Thumbnails/<key>.png or ImageIO
   thumbnail / .lumora PNG / first movie frame ─▶ disk + memory cache ─▶ set_thumbnail
window open ─▶ OCR backfill in batches of 12 (Vision, newest first) ─▶ history.json
captures, editor saves, .lumora writes, recordings, Quick Access Save ─▶ history_note
```

**Auto-tag rules · 自动标签规则 · 自動標籤規則**

- `history::tag_rules::Rules` validates editor input and local JSON through `put`. `preview` matches the original tag sets across unarchived screenshots. `Plan::finish` keeps only accepted additions. The preference queue rechecks sources and tags before `checked_edit::persist` publishes the index. Only success replaces `last_auto_tags`. Undo checks the expected tag set before restoring each original set in one write.
- `Rules::put` 统一校验编辑输入和本地 JSON。预览依据未归档截图原有的标签，收藏锁定，已有标签需逐张主动加入。保存队列复核来源和标签后原子写入。只有成功才更新本次运行的撤销记录。撤销前整批核对预期标签。
- `Rules::put` 統一驗證編輯輸入和本機 JSON。預覽依據未封存截圖原有的標籤，最愛項目鎖定，已有標籤需逐張主動加入。儲存佇列重新核對來源和標籤後以原子方式寫入。只有成功才更新本次執行的復原記錄。復原前整批核對預期標籤。

**Window timeline · 窗口时间线 · 視窗時間軸**

- `history::timeline::Timeline` groups the original snapshot within the selected section by bound source metadata, ordered by capture time then path. `compare` aligns the current pair of indexed OCR texts by longest common subsequence of lines. `timeline::page` measures UTF-16 spans for AppKit. `history_window_timeline` checks the live window, index and file before calling `history_reopen`.
- 时间线依据截图绑定的窗口来源在同一分区聚合，按时间和路径排序。仅对当前一对的索引 OCR 行求最长公共子序列。界面按 UTF-16 范围高亮。跳转前核对窗口代次、索引和文件，再复用 `history_reopen`。
- 時間軸依截圖綁定的視窗來源在同一分區彙整，按時間和路徑排序。僅對目前一對的索引 OCR 行求最長共同子序列。介面依 UTF-16 範圍反白。跳轉前核對視窗代次、索引和檔案，再沿用 `history_reopen`。

**Batch annotation templates · 批量标注模板 · 批次標註範本**

- `HistorySearch::checked_annotations` freezes the checked rows. `TemplatePlan::review_page` decodes up to eight thumbnails per page. The preference queue rechecks each source and publishes next-mark styles in one index write. `HistoryState::last_templates` holds the inverse for successful changes only. Undo checks the entire batch before restoring any style. A failed or empty batch keeps the previous undo available.
- `TemplatePlan` 按勾选快照逐页预览，每页最多解码 8 张缩略图。保存队列逐项复核，跳过失效项，一次写入下一笔样式。当前运行只保留最近一次成功改动的反向计划。整批撤销须全部通过复核，失败或无更改的批次不占用撤销位置。
- `TemplatePlan` 依勾選快照逐頁預覽，每頁最多解碼 8 張縮圖。儲存佇列逐項複核，略過失效項目，一次寫入下一筆樣式。本次執行只保留最近一次成功變更的反向計畫。整批復原須全部通過複核，失敗或沒有變更的批次不會取代上次復原記錄。

**OCR search matches · OCR 搜索命中 · OCR 搜尋結果**

- `State::resolve_open` reads the live query. `Query::matched_terms` supplies the same successful branches to snippets and `HistorySearch::ocr_request`. Only screenshot text hits trigger a local Vision pass. `Request::locate` checks the indexed excerpt, orders runs with `ocr_lines` and estimates word bounds from glyph advances. The read-only viewer scrolls a top-down pixel canvas and updates the highlight and count. Missing coordinates or divergent text fall back to `history_reopen`. A newer open or a closed window invalidates late results.
- 激活结果时，卡片摘要与定位共用当前查询中匹配成功的分支。仅截图 OCR 文字命中时才在本机重新识别。核对索引节选后，按阅读顺序和字宽估算像素框。只读视图随跳转滚动，更新高亮与计数。无坐标或文字不符时沿用整图打开路径。后续打开或关闭窗口会使旧结果失效。
- 啟用結果時，卡片摘要與定位共用目前查詢中符合的分支。僅截圖 OCR 文字符合時才在本機重新辨識。核對索引節錄後，依閱讀順序與字寬估算像素框。唯讀檢視會隨跳轉捲動，更新醒目標示與計數。沒有座標或文字不符時沿用整圖開啟流程。後續開啟或關閉視窗會使舊結果失效。

**Batch watermark · 批量水印 · 批次浮水印**

- **Organize… → Batch Watermark…** renders a single Unicode stamp on the main thread. The worker decodes one checked image at a time. Both preview and export use `history::watermark::Stamp` with the same pixel origin and premultiplied alpha. After confirmation each PNG uses its own `long_image::Staged::commit`. Failed rows retain their source paths and successful copies remain in History.
- **批量整理… → 批量水印…** 在主线程生成一次文字位图，后台逐张解码。预览与导出共用相同的像素坐标和预乘透明度。确认后逐张核验源图并独立入库，失败项保留源路径，成功项不回退。
- **批次整理… → 批次浮水印…** 在主執行緒產生一次文字點陣圖，背景逐張解碼。預覽與匯出共用相同的像素座標與預乘透明度。確認後逐張核對來源圖片並獨立加入歷史庫，失敗項目保留來源路徑，成功項目不受影響。

**Comparison sheets and color palettes · 拼版与配色板 · 拼版與調色盤**

| Language | Compare 2–9 PNGs | Sample one PNG |
|---|---|---|
| English | **Organize… → Compare Screenshots…** | **Organize… → Color Picker & Palettes…** |
| 简体中文 | **批量整理… → 多图拼版对比…** | **批量整理… → 取色与配色板…** |
| 繁體中文 | **批次整理… → 多圖拼版對比…** | **批次整理… → 取色與調色盤…** |

- **English** — Both actions use the bounded PNG decoder and verify the file identity. In `history::collage`, AppKit supplies caption pixels before `Composition::row` generates the preview and streamed PNG. `stage_png` and `Staged::commit` recheck sources before publication and registration. In `history::palette`, `Screenshot` samples the original pixels on white. `Rgb8::contrast` grades the unrounded ratio. `Library::apply` checks the previous bytes and atomically saves named palettes in `color-palettes.json` beside settings.
- **简体中文** — 两个入口共用有尺寸上限的 PNG 解码器并核验文件身份。拼版先用 AppKit 绘制标题，预览与 PNG 流编码共用同一行像素计算。发布和入库前复核源图。取色使用白底合成的原图像素，按完整比值判级。配色板保存前核对磁盘内容，以原子方式写入设置目录中的 `color-palettes.json`。
- **繁體中文** — 兩個入口共用有尺寸上限的 PNG 解碼器並驗證檔案身分。拼版先以 AppKit 繪製標題，預覽與 PNG 串流編碼共用相同的逐列像素計算。發佈和加入歷史庫前再次檢查來源圖片。取色使用白底合成的原圖像素，依完整比值判定等級。調色盤儲存前核對磁碟內容，以原子方式寫入設定目錄中的 `color-palettes.json`。

Offline filters · 离线测试筛选器 · 離線測試篩選器

```bash
cargo test -p lumora-core history::collage:: -- --test-threads=1
cargo test -p lumora-core history::palette:: -- --test-threads=1
PNG_RLIB="$png_rlib" bash scripts/test_history_overview.sh "$core_rlib" "$deps" history_collage:: history_palette::
```

**Checked PNG workflows**

| Language | Vertical stitching | Local batch redaction | Restore original entries |
|---|---|---|---|
| English | **Organize… → Stitch Screenshots…** | **Organize… → Batch Redact…** | **Organize… → View Archive** → **Archive → Restore Checked to History** |
| 简体中文 | **批量整理… → 多图拼接长图…** | **批量整理… → 批量敏感信息打码…** | **批量整理… → 查看归档区** → **归档区 → 将勾选项恢复到历史列表** |
| 繁體中文 | **批次整理… → 多圖拼接長圖…** | **批次整理… → 批次敏感資訊打碼…** | **批次整理… → 檢視封存區** → **封存區 → 將勾選項目還原到歷史列表** |

- **English** — `HistorySearch::checked_items` freezes display order and file identities. `history::long_image` compares adjacent rows, validates manual trims and streams centered RGB via `write_long_png`. `history::mask` uses fresh Vision boxes and local rules. The review retains all scans under one 256 MiB pixel budget. Preview and PNG share the active rectangles and opaque black fill. Each change requires a fresh preview. `Staged::commit` checks identities again and uses `checked_edit::persist` to register copies and optionally archive originals in one revision. Original PNGs and documents stay in place. `ArchivePlan` restores their visibility.
- **简体中文** — 两项操作按列表顺序保存勾选路径和文件身份。长图比较相邻边缘，校验手动裁剪量，逐行输出居中的 RGB。打码用新识别的 Vision 文字框和本机规则，预览和导出共用已勾选及手动补充的黑色遮罩，修改后需再次核对。提交前再次核对文件身份，一次写入副本记录及可选的原图归档状态。原 PNG 和文档留在原处，恢复归档条目即可重新显示。
- **繁體中文** — 兩項操作依清單順序保存勾選路徑和檔案身分。長圖比對相鄰邊緣，驗證手動裁剪量，逐列輸出置中的 RGB。打碼使用新辨識的 Vision 文字框和本機規則，預覽和匯出共用已勾選及手動補上的黑色遮罩，修改後需再次核對。寫入前再次核對檔案身分，一次寫入副本記錄及選用的原圖封存狀態。原 PNG 和文件留在原處，還原封存項目即可重新顯示。

The mask preview keeps automatic proposals separate from active rectangles.
`Preview::update` validates all per-image checkboxes and up to 64 manual
rectangles per image before replacing any active set. Coordinates are
top-left source pixels with exclusive right and bottom edges. Dragging
rounds outwards. The thumbnail projects the same rectangles outwards to
keep thin masks visible. An invalid edit leaves the last valid preview
intact and prevents confirmation. The writer skips unchecked images and
rejects any requested output without an active mask. Copies start with
fresh history entries and carry no OCR text, tags or editable documents.

Both workflows stage files privately and publish with exclusive hard links. On index failure, cleanup checks file identities before removing outputs. For offline testing, set `PNG_RLIB` to the capture crate’s png library. Pass the core rlib, dependency directory and filters `history_long_image:: history_mask::` to `scripts/test_history_overview.sh`. The harness supplies synthetic pixels, Vision boxes and modal input.

两项操作都通过私有临时文件和独占硬链接发布。索引失败时，清理前会核对文件身份。离线测试将 `PNG_RLIB` 指向截图模块的 png 库，再向上述脚本传入核心 rlib、依赖目录和两个过滤条件。测试使用合成像素、模拟识别框和对话框输入。

兩項操作都透過私有暫存檔和獨占硬連結發布。索引失敗時，清理前會核對檔案身分。離線測試將 `PNG_RLIB` 指向截圖模組的 png 函式庫，再向上述指令稿傳入核心 rlib、相依目錄和兩個篩選條件。測試使用合成像素、模擬辨識框和對話框輸入。

Index writes run on workers under the index mutex. The main thread uses
snapshots and nonblocking checks. History deletion requires confirmation
and uses the system Trash. See the [three-language history guide](docs/history-keyboard.md).

#### OCR word review

| Language | One checked screenshot with indexed text | Save | Session undo |
| --- | --- | --- | --- |
| English | **Organize… → Review OCR Words…** | **Apply OCR Changes** | **Organize… → Undo Last OCR Replacement** |
| 简体中文 | **批量整理… → OCR 词语质检…** | **确认修改 OCR** | **批量整理… → 撤销上次 OCR 替换** |
| 繁體中文 | **批次整理… → OCR 詞語檢查…** | **確認修改 OCR** | **批次整理… → 復原上次 OCR 取代** |

`HistoryAction::ReviewOcrWords` reaches `App::history_review_ocr`.
`ReviewQueue::prepare` checks the capture identity before and after the
local Vision pass. Only an exact match between `ocr::assemble` and the
indexed string permits run scores in [0, 0.80) to flag overlapping words.
The lowest overlapping score belongs to a run, which can span several
words. Character rules also work without scores and catch damaged glyphs,
digits inside letters and lookalike letters inside numbers. Multiple flags
on one source range yield one decision. Repeated words remain independent.

`history_window::ocr_review::review` shows progress and editable context.
`ReviewQueue::decide` builds a corrected prefix while keeping later offsets
in the original string. A nonblank correction is limited to 256 characters
on one line. Each indexed result must fit 20,000 characters. Accepting the
remainder keeps the current word and all following words. Cancelling,
ignoring or confirming without corrections never writes an index.

`ReviewQueue::into_plan` builds a preview with `ReplacePlan::corrections`.
Explicit approval sends it to `App::commit_ocr_edit`. The checked edit
transaction verifies the row, source and disk index before replacing
`history.json`. The updated snapshot refreshes search. Review and literal
replacement share one in-memory undo slot. The original image and editable
document stay unchanged.

简体中文 · 先搜索再勾选一张有 OCR 索引文字的截图。字符规则始终生效。仅当本机复核文字与索引完全一致时，才加入置信度低于 80% 的片段中的词。同一位置只核对一次。确认和忽略只在本次有效，修正写入 `history.json`，与查找替换共用一次撤销。

繁體中文 · 先搜尋再勾選一張有 OCR 索引文字的截圖。字元規則持續生效。只有本機辨識文字與索引完全一致時，才加入信賴度低於 80% 的片段中的詞。同一位置只核對一次。確認與忽略只在本次有效，修正寫入 `history.json`，與尋找及取代共用一次復原。

#### Targeted checks for word review and annotation versions

Run from the repository root. The two scripts use an up-to-date
`lumora_core` library and its matching dependency directory. Pass their
actual paths if the build uses a different target directory.

```sh
cargo test -p lumora-core --lib -- --test-threads=1 history::ocr_review:: history::ocr_replace:: lumora_doc::versions::tests:: i18n::tests::every_key_has_all_languages i18n::tests::placeholders_match_across_languages
cargo build -p lumora-core
bash scripts/test_history_overview.sh target/debug/liblumora_core.rlib target/debug/deps history_review:: history_ocr_replace::
bash scripts/test_annotation_versions.sh target/debug/liblumora_core.rlib target/debug/deps
```

The tests use synthetic captures. Verify Vision confidence, the native
picker, side-by-side image rendering and keyboard undo separately on macOS.
See the [trilingual guide](docs/history-keyboard.md) for the exact actions.

#### Offline OCR translation

| Language | Capture History | Direction | Terms | Line | All pages |
| --- | --- | --- | --- | --- | --- |
| English | **Organize… → Translate OCR Text…** | **Switch Direction** | **Glossary…** | **Copy** | **Copy All Translations** |
| 简体中文 | **批量整理… → OCR 文字翻译对照…** | **切换方向** | **术语表…** | **复制** | **复制全部译文** |
| 繁體中文 | **批次整理… → OCR 文字翻譯對照…** | **切換方向** | **術語表…** | **複製** | **複製全部譯文** |

`HistoryAction::TranslateOcr` carries one checked path. The app validates
the source and index and gives `history_window::ocr_translation::Panel`
the saved OCR text, including corrections. The panel always identifies
the offline dictionary and rules. It makes no network, AI or Vision
request. The first alphabetic character suggests a direction. Switching
always starts from the original. Both Chinese scripts are recognized.
The Traditional Chinese UI prefers Traditional Chinese output.

`history::ocr_translation::Translation` preserves empty rows across CRLF,
CR, LF and Unicode line breaks. Twelve rows share a page. Row copies
contain the translation alone. Whole copies join all pages with LF.
The 20,000-character index limit triggers a warning. A source change,
index edit, closed window or newer clipboard write blocks stale delivery.

`ocr-glossary.txt` lives beside settings. Each line gives an English
term and its Chinese counterpart separated by `=`. Both columns must
be unique. Validation limits the list to 128 pairs, 96 characters per
term and 128 KiB in total. Custom matches take precedence over built-in
phrases in both directions. The matcher does not translate its own output.
The editor rechecks the previous draft before atomic replacement. If
loading fails, the panel labels its overrides as temporary and leaves the
unreadable file untouched.

#### Targeted checks for offline translation and annotation layers

Run from the repository root with synthetic inputs. Substitute the actual
library and dependency paths when using an isolated build.

```sh
cargo test -p lumora-core --lib -- --test-threads=1 history::ocr_translation:: annotate::editor::layers:: lumora_doc::versions::tests::layer_metadata i18n::tests::language_resolution i18n::tests::every_key_has_all_languages i18n::tests::placeholders_match_across_languages
cargo build -p lumora-core
bash scripts/test_history_overview.sh target/debug/liblumora_core.rlib target/debug/deps ocr_translation::tests::
bash scripts/test_annotation_versions.sh target/debug/liblumora_core.rlib target/debug/deps layer_manager::dialog::
```

The fixtures exercise production menu dispatch, clipboard guards, layer
cache operations and versioned document writes. They substitute modal
input and platform services. On macOS, check wrapped rows, repeated
copies, layer visibility in exported pixels and reopening the editable
document. See the [three-language guide](docs/history-keyboard.md).

#### OCR table review

**Organize… → Extract OCR Table…** sends `HistoryAction::ReviewOcrTable`
for exactly one checked path. `App::history_table` runs
`HistoryItem::ocr_table` on a worker. The detector in
`crates/lumora-core/src/history/ocr_table/detect.rs` handles tabs and
visual spacing. It can also group Vision rectangles with
`ocr::for_each_line` when the assembled text agrees with the indexed
excerpt. A missing entry can trigger recognition. A stored blank stays
blank. At the 20,000-character limit the flow requests the full reading.

Vision columns use horizontal bands. Narrow runs seed bands before wider
runs. Repeated bands establish the outer bounds. A distinct band inside
those bounds can hold a single value, preserving sparse columns even
when no row is complete. A run overlapping several bands stays
in the first covered cell and the remaining slots are editable blanks.
An adjoining full-width title or total stays in the grid. If evidence is
sparse, median edges from the widest rows provide fallback positions.
The largest block by multi-column row count wins, with the first winning
ties. At least two rows must show alignment. The 1,024-cell limit applies
after padding. `history_window::ocr_table::review` returns row-major edits
and a format. `Table::render` produces TSV, CSV with CRLF record breaks,
or Markdown with a header. TSV is the default. All formats consume the
same corrected grid. CSV shares field quoting with history export and
preserves empty columns, including those under a spanning label.
The copy guard checks the window, committed row and pasteboard.
The worker rechecks file identity. Corrections never write to history.

#### OCR extraction workbench

`HistoryAction::OcrWorkbench` freezes a single indexed capture. The pure
`history::ocr_entities::workbench::extract` scanner reuses the four scalar
recognizers outside code blocks. It preserves code indentation and repeated
table rows. Stable grouping keeps reading order within each category.
`review_workbench` validates both snapshots and the current clipboard request.
`Workbench::into_note` builds a localized block for `Confirmed::append_notes`,
which verifies the file and atomically updates the existing history note.

#### Similar screenshot cleanup

`HistoryAction::CleanupSimilar` uses `find_cleanup` over unarchived captures
in newest-first order with path ties. Equal PNG bytes qualify directly.
Other pairs must pass the visual aspect and color gates. The Dice score
uses distinct lowercase character trigrams after whitespace removal.
Scores of 92% or more allow ten changed bits per hash, 78–91% allow six,
and lower scores reject the pair. Fewer than four distinct trigrams on
either side restrict each hash to three changed bits. Every pair must pass.
The sharpness suggestion ranks mean squared luminance gradients on
thumbnails, then pixel area, capture time and path.

`Plan::recycle` rechecks protection, source contents and the disk index.
It records the actual Finder Trash destinations for both PNGs and sidecars.
`CleanupBatch::restore` checks all destinations before the first move.
Failures trigger reverse moves without overwriting files. Missing receipts
or incomplete rollback require checking Finder. `last_cleanup` holds only
the latest successful batch in memory until undo or process exit.

The offline history harness uses synthetic images, modal responses and
Trash destinations. Run `ocr_workbench::` and `history_cleanup::` through
`scripts/test_history_overview.sh`. Run each module’s ignored
`default_english_entry` separately in a fresh process.

#### Visual duplicate review

**Organize… → Group Similar Screenshots…** sends
`HistoryAction::FindNearDuplicates`. The app calls
`history_find_duplicates(true)` for all unarchived screenshots. The
separate **Find Duplicates…** button passes `false` for byte and OCR
matching. Both flows review groups on the main thread without holding
the index lock.

The visual flow decodes a thumbnail with a 144-pixel maximum edge.
`history::duplicates::PerceptualHash` pools premultiplied BGRA pixels
by area for 9×8 dHash and 8×8 aHash. Each 64-bit hash permits at most
six differing bits. Aspect ratios must be within 5% and each mean RGB
channel within 24 levels. `find_visual` walks newest first and requires
every pair in a group to pass. The displayed score is the lowest integer
percentage of equal bits across the two hashes. Hashes stay in memory.

`Plan::keep_checked` excludes the keeper, favorites, tagged and unchecked
items. The default is the newest favorite or the newest image. Largest
uses file bytes. After final confirmation, `Plan::apply_recoverable`
rechecks sources and records system Trash destinations for complete
moves. `Undo::restore` runs only from the result dialog, verifies content
and identity, and refuses occupied image or document paths. Finder
recovery remains available for files still in the Trash but cannot
reconstruct removed history details.

For targeted verification, run `cargo test -p lumora-core -- history::ocr_table:: history::duplicates:: i18n::tests:: --test-threads=1`.
After building the current core library, exercise both Organize commands with
`bash scripts/test_history_overview.sh target/debug/liblumora_core.rlib target/debug/deps history_table:: history_near::`.
The harness uses synthetic images and substitutes platform dialogs, Vision,
the pasteboard and Trash. Check native interactions separately on macOS.

### Trim, GIF and burned-in subtitles

```
Quick Access "Trim / GIF…" / history ─▶ apps/lumora::clip_flow ─▶ lumora_ui::trim_window
   Save Trimmed ─▶ global queue: lumora_capture::clip (AVAssetExportSession passthrough)
      ─▶ lumora_core::clip shifts .events.json / transcript ─▶ Quick Access
   Export GIF… ─▶ AVAssetImageGenerator frames ─▶ ImageIO GIF (≤ 1200 frames)
transcript window "Burn In Subtitles…" ─▶ apps/lumora::subtitle_flow
   ─▶ lumora_core::transcript::burn (layout) ─▶ lumora_capture::burn
      (composition + Core Animation text layers, HighestQuality export) ─▶ Quick Access
```

Both exports report progress and can be cancelled from their window.

### Keystroke HUD and scrolling capture

* **Keystroke HUD** — while a recording runs (opt-in), `lumora_capture::keys`
  installs a listen-only session event tap (Input Monitoring);
  `lumora_core::keystroke` decides what may be shown and merges repeats;
  `lumora_ui::keystroke_hud` draws the pill, which the recorder's content
  filter explicitly lets into the video (like the click ripples).
* **Scrolling capture** — ⌥⇧S → live overlay in `Scroll` mode → area →
  `apps/lumora::scroll_flow` screenshots it every 150 ms (SCScreenshotManager
  → BGRA) and feeds `lumora_core::scroll_capture` (row-hash offset, sticky
  bands, 20,000 px cap); `lumora_ui::scroll_hud` shows the frame count with
  Done / Cancel; the result goes through `finish_capture`.

### Recording → tutorial

`apps/lumora::tutorial_flow`: `.events.json` → `lumora_core::tutorial`
steps (outside clicks dropped, double / rapid clicks merged, ≤ 40 steps) →
background: `lumora_capture::tutorial` grabs a keyframe 0.12 s after each
click, draws a ring, crops around it, saves `<stem>.tutorial/step-NN.png`
and reads an OCR hint → titles from AI (text only: click kind, app, window
title, OCR hint) or local templates → `<stem>.steps.json` →
`tutorial_window` (edit, Export Markdown / HTML, Copy Markdown). Loaded
steps are sanitised to safe relative image paths.

### Subtitles, summary and chapters

`apps/lumora::transcribe_flow` on a background queue, cancellable at every
stage: Speech permission (asked on main first) → export the chosen audio
track(s) to a temp `.m4a` → recognise with `SFSpeechRecognizer` (on-device,
strict mode optional; `words::group_words` makes segments) or the AI
provider's `/audio/transcriptions` (≤ 25 MB) → normalise → summary and
chapters (AI text-only when on, else local from pauses and clicks) →
`<stem>.transcript.json` → `transcript_window` (edit lines, Export SRT /
VTT, Copy Chapters / Summary; edits saved on close). The temp audio is
always deleted.

### Share links

The current export flows stop at a local file or clipboard result. A future
share action should pass that final path to `lumora_core::share::ShareAdapter`.
The core contract carries a private/public privacy switch, an optional expiry,
and an idempotent revoke operation.

`S3CompatibleShareAdapter` owns object-key naming and forwards upload,
metadata, URL creation and deletion to an injected `S3CompatibleStore`. The
store is the only layer that knows credentials, signing, HTTP and the S3/R2
endpoint. Private URLs must be signed or protected by an equivalent gateway.
Public-object expiry must be enforced by the store or gateway.

`LocalFileShareAdapter` is the first implementation. It copies the file under
an opaque directory, writes a manifest, enforces expiry in its test read hook,
and deletes the directory on revoke. No cloud client or network request is
part of the core crate.

## Motion

Two mechanisms, one model (`lumora_core::spring::Spring`):

* **Layers** — `util::spring_animation` builds a `CASpringAnimation` with the
  same mass/stiffness/damping and a duration equal to the spring's computed
  settling time, so CA never truncates the curve.
* **Windows and multi-layer geometry** — `anim::WindowSpring` and
  `anim::RectSpring` sample the analytic solution on a 120 Hz timer.
  Retargeting carries velocity over (`SpringAnimator::retarget_with`), so the
  Quick Access stack and the overlay highlight flow instead of jumping.

Live tracking (dragging a selection) is deliberately *not* animated.

## Error handling

`CaptureError` covers permission, vanished targets, framework errors and
write failures. Flows reset to `Idle` and surface errors: onboarding for
permission, otherwise a localised toast (`App::notify` /
`App::fail_with` → `lumora_ui::toast`). Shortcuts another app holds are
toasted once and outlined in the Shortcuts tab. Settings never fail to load: corrupt
files are backed up and defaults used.

## Unsafe code

Unsafe is confined to FFI calls the bindings mark unsafe (mostly
ScreenCaptureKit/AVFoundation methods, CF bridging, Carbon). Each block has a
`SAFETY:` comment. `SendBox` is the only manual `Send` impl and every
construction documents its synchronisation argument.
