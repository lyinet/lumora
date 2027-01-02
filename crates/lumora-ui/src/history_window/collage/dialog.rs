use super::*;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSControlTextEditingDelegate, NSTextFieldDelegate};

const WIDTH: f64 = 540.;

struct CellTitle {
    kind: Retained<NSPopUpButton>,
    text: Retained<NSTextField>,
}

struct Controls {
    source: Preview,
    layout: Retained<NSPopUpButton>,
    gap: Retained<NSTextField>,
    background: Retained<NSTextField>,
    titles: Vec<CellTitle>,
    image: Retained<NSImageView>,
    status: Retained<NSTextField>,
    export: Retained<NSButton>,
    sheet: RefCell<Option<Composition>>,
}

impl Controls {
    fn draft(&self) -> Draft {
        let mode = match self.layout.indexOfSelectedItem() {
            1 => Mode::Horizontal,
            2 => Mode::Vertical,
            _ => Mode::Grid,
        };
        let titles = self
            .titles
            .iter()
            .map(|row| {
                let kind = row.kind.indexOfSelectedItem();
                row.text.setEnabled(kind == 2);
                match kind {
                    0 => Title::Hidden,
                    1 => Title::FileName,
                    _ => Title::Custom(row.text.stringValue().to_string()),
                }
            })
            .collect();
        Draft {
            mode,
            gap: self.gap.stringValue().to_string(),
            color: self.background.stringValue().to_string(),
            titles,
        }
    }

    fn refresh(&self) {
        let rendered = self.draft().render(&self.source, caption::draw).and_then(|(sheet, status)| {
            let (w, h, bytes) = sheet.thumbnail();
            let cg =
                lumora_capture::image::from_bgra(w, h, &bytes).map_err(|_| tr(Msg::HistoryCollageRender).to_owned())?;
            let ns = NSImage::initWithCGImage_size(NSImage::alloc(), &cg, CGSize::new(w as f64, h as f64));
            self.image.setImage(Some(&ns));
            Ok((sheet, status))
        });
        let (sheet, status) = match rendered {
            Ok((sheet, status)) => (Some(sheet), status),
            Err(message) => {
                self.image.setImage(None);
                (None, message)
            }
        };
        let text = NSString::from_str(&status);
        self.status.setStringValue(&text);
        self.status.setToolTip(Some(&text));
        self.image.setAccessibilityLabel(Some(&text));
        self.export.setEnabled(sheet.is_some());
        self.sheet.replace(sheet);
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LumoraComparisonDelegate"]
    #[ivars = Controls]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}
    unsafe impl NSControlTextEditingDelegate for Delegate {
        #[unsafe(method(controlTextDidChange:))]
        fn changed(&self, _note: &NSNotification) {
            self.ivars().refresh();
        }
    }
    unsafe impl NSTextFieldDelegate for Delegate {}

    impl Delegate {
        #[unsafe(method(menuChanged:))]
        fn menu_changed(&self, _sender: &AnyObject) {
            self.ivars().refresh();
        }
    }
);

fn label(mtm: MainThreadMarker, view: &NSView, frame: Rect, text: &str) -> Retained<NSTextField> {
    let title = NSString::from_str(text);
    let field = NSTextField::labelWithString(&title, mtm);
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
    field.setToolTip(Some(&title));
    field.setFrame(cg_rect(frame));
    view.addSubview(&field);
    field
}

fn field(mtm: MainThreadMarker, view: &NSView, frame: Rect, hint: &str, value: &str) -> Retained<NSTextField> {
    let input = NSTextField::textFieldWithString(&NSString::from_str(value), mtm);
    input.setFrame(cg_rect(frame));
    input.setAccessibilityLabel(Some(&NSString::from_str(hint)));
    view.addSubview(&input);
    input
}

fn menu(mtm: MainThreadMarker, view: &NSView, frame: Rect, hint: &str, choices: &[Msg]) -> Retained<NSPopUpButton> {
    let menu = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), cg_rect(frame), false);
    for &key in choices {
        menu.addItemWithTitle(&NSString::from_str(tr(key)));
    }
    menu.setAccessibilityLabel(Some(&NSString::from_str(hint)));
    view.addSubview(&menu);
    menu
}

pub(super) fn problems(mtm: MainThreadMarker, rows: &[String]) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryCollageSources)));
    let frame = Rect::new(0., 0., WIDTH, rows.len() as f64 * 24.);
    let list = FlippedView::new(mtm, cg_rect(frame));
    for (i, text) in rows.iter().enumerate() {
        label(mtm, &list, Rect::new(0., i as f64 * 24., WIDTH, 22.), text);
    }
    alert.setAccessoryView(Some(&list));
    alert.runModal();
}

pub(super) fn run(mtm: MainThreadMarker, source: Preview) -> Option<Composition> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryCollage)));
    alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryCollageHelp)));
    let export = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryLongExport)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    let view = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., WIDTH, 416.)));
    for (key, x, w) in
        [(Msg::HistoryCollageLayout, 0., 180.), (Msg::HistoryLongGap, 192., 140.), (Msg::HistoryLongColor, 348., 192.)]
    {
        label(mtm, &view, Rect::new(x, 394., w, 22.), tr(key));
    }
    let layout = menu(
        mtm,
        &view,
        Rect::new(0., 364., 180., 28.),
        tr(Msg::HistoryCollageLayout),
        &[Msg::HistoryCollageGrid, Msg::HistoryCollageHorizontal, Msg::HistoryCollageVertical],
    );
    layout.selectItemAtIndex(0);
    let gap = field(mtm, &view, Rect::new(192., 364., 140., 28.), tr(Msg::HistoryLongGap), "16");
    let background = field(mtm, &view, Rect::new(348., 364., 192., 28.), tr(Msg::HistoryLongColor), "#FFFFFF");
    let image = NSImageView::initWithFrame(NSImageView::alloc(mtm), cg_rect(Rect::new(0., 187., WIDTH, 168.)));
    image.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    view.addSubview(&image);
    let status = label(mtm, &view, Rect::new(0., 159., WIDTH, 23.), "");
    status.setAlignment(NSTextAlignment::Center);
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0., 0., WIDTH, 154.)));
    scroll.setHasVerticalScroller(true);
    let rows = FlippedView::new(mtm, cg_rect(Rect::new(0., 0., WIDTH - 20., source.names().len() as f64 * 51.)));
    let mut titles = Vec::new();
    for (i, name) in source.names().enumerate() {
        let y = 51. * i as f64;
        let title = format!("{}. {name}", i + 1);
        label(mtm, &rows, Rect::new(0., y, WIDTH - 20., 20.), &title);
        let hint = format!("{} · {title}", tr(Msg::HistoryCollageTitle));
        let kind = menu(
            mtm,
            &rows,
            Rect::new(0., y + 20., 148., 28.),
            &hint,
            &[Msg::HistoryCollageNone, Msg::HistoryCollageFile, Msg::HistoryCollageCustom],
        );
        kind.selectItemAtIndex(1);
        let text = field(mtm, &rows, Rect::new(156., y + 20., WIDTH - 180., 28.), &hint, "");
        text.setPlaceholderString(Some(&NSString::from_str(tr(Msg::HistoryCollageCustom))));
        titles.push(CellTitle { kind, text });
    }
    scroll.setDocumentView(Some(&rows));
    view.addSubview(&scroll);
    alert.setAccessoryView(Some(&view));
    alert.window().setInitialFirstResponder(Some(&layout));
    let controls =
        Controls { source, layout, gap, background, titles, image, status, export, sheet: RefCell::new(None) };
    let this = Delegate::alloc(mtm).set_ivars(controls);
    // SAFETY: NSObject initialization. Retain the delegate for the entire modal
    // loop. Text fields and popups hold only weak references to it.
    let delegate: Retained<Delegate> = unsafe { msg_send![super(this), init] };
    let c = delegate.ivars();
    for popup in std::iter::once(&c.layout).chain(c.titles.iter().map(|r| &r.kind)) {
        unsafe {
            popup.setTarget(Some(&delegate));
            popup.setAction(Some(objc2::sel!(menuChanged:)));
        }
    }
    for input in [&c.gap, &c.background].into_iter().chain(c.titles.iter().map(|r| &r.text)) {
        unsafe { input.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    }
    c.refresh();
    if alert.runModal() != NSAlertFirstButtonReturn {
        return None;
    }
    c.sheet.take()
}
