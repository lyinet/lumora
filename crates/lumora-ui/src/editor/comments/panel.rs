//! The scrolling list and fixed actions share one editor window. Keep a
//! single row target alive even when a click rebuilds the document view.
use super::super::views::FlippedView;
use super::*;
use crate::util::{cg_rect, ActionTarget};
use lumora_core::geometry::Rect;
use objc2::{rc::Retained, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSAlertSecondButtonReturn, NSAutoresizingMaskOptions, NSButton, NSColor, NSFont,
    NSLineBreakMode, NSScrollView, NSTextAlignment, NSTextField, NSTextView, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
};
use objc2_foundation::NSString;
use std::rc::Rc;

pub(in crate::editor) const WIDTH: f64 = 310.;
const PAD: f64 = 12.;
const INNER: f64 = WIDTH - 2. * PAD;

pub(in crate::editor) struct Panel {
    pub view: Retained<NSVisualEffectView>,
    count: Retained<NSTextField>,
    scroll: Retained<NSScrollView>,
    reply: Retained<NSButton>,
    status: Retained<NSButton>,
    export: Retained<NSButton>,
    row_target: Retained<ActionTarget>,
    _targets: Vec<Retained<ActionTarget>>,
}

fn label(mtm: MainThreadMarker, view: &NSView, value: &str, frame: Rect) -> Retained<NSTextField> {
    let field = NSTextField::wrappingLabelWithString(&NSString::from_str(value), mtm);
    field.setFrame(cg_rect(frame));
    field.setLineBreakMode(NSLineBreakMode::ByCharWrapping);
    view.addSubview(&field);
    field
}

fn button(mtm: MainThreadMarker, title: &str, target: &ActionTarget, frame: Rect) -> Retained<NSButton> {
    // SAFETY: the panel retains the target for the lifetime of every control.
    let b = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(title), Some(target), Some(ActionTarget::action()), mtm,
        )
    };
    b.setFrame(cg_rect(frame));
    b
}

impl Panel {
    pub(in crate::editor) fn new(
        mtm: MainThreadMarker, width: f64, height: f64, on: Rc<dyn Fn(Action)>,
    ) -> Self {
        let view = NSVisualEffectView::initWithFrame(
            NSVisualEffectView::alloc(mtm), cg_rect(Rect::new(width - WIDTH, 0., WIDTH, height)),
        );
        view.setMaterial(NSVisualEffectMaterial::Sidebar);
        view.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        view.setState(NSVisualEffectState::FollowsWindowActiveState);
        view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewHeightSizable);
        view.setHidden(true);
        let top = NSAutoresizingMaskOptions::ViewMinYMargin;
        let title = label(mtm, &view, tr(Msg::ReviewTitle), Rect::new(PAD, height-34., INNER-80., 24.));
        title.setFont(Some(&NSFont::boldSystemFontOfSize(16.)));
        title.setAutoresizingMask(top);
        let count = label(mtm, &view, "", Rect::new(PAD, height-56., INNER, 20.));
        count.setAutoresizingMask(top);
        count.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let help = label(mtm, &view, tr(Msg::ReviewHelp), Rect::new(PAD, height-113., INNER, 54.));
        help.setFont(Some(&NSFont::systemFontOfSize(12.)));
        help.setAutoresizingMask(top);
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm), cg_rect(Rect::new(0., 82., WIDTH, height-196.)),
        );
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        view.addSubview(&scroll);
        let mut targets = Vec::new();
        let mut control = |key, action, frame| {
            let on = on.clone();
            let target = ActionTarget::new(mtm, move |_| on(action));
            let b = button(mtm, tr(key), &target, frame);
            view.addSubview(&b);
            targets.push(target);
            b
        };
        let close = control(Msg::ReviewClose, Action::Close, Rect::new(WIDTH-90., height-39., 80., 30.));
        close.setAutoresizingMask(top);
        let reply = control(Msg::ReviewReply, Action::Reply, Rect::new(PAD, 44., 138., 30.));
        let status = control(Msg::ReviewResolve, Action::ToggleStatus, Rect::new(158., 44., 140., 30.));
        let export = control(Msg::ReviewExport, Action::Export, Rect::new(PAD, 10., INNER, 30.));
        let row_target = ActionTarget::new(mtm, move |sender| {
            if let Some(row) = sender.downcast_ref::<NSButton>() {
                on(Action::Select(row.tag() as usize));
            }
        });
        Self { view, count, scroll, reply, status, export, row_target, _targets: targets }
    }

    pub(super) fn render(&self, review: &Review, selected: Option<usize>) {
        let mtm = self.view.mtm();
        self.count.setStringValue(&NSString::from_str(&summary(review)));
        let current = selected.and_then(|i| review.threads().get(i));
        self.reply.setEnabled(current.is_some());
        self.status.setEnabled(current.is_some());
        self.export.setEnabled(!review.is_empty());
        let status = if current.is_some_and(|t| t.resolved) { Msg::ReviewReopen } else { Msg::ReviewResolve };
        self.status.setTitle(&NSString::from_str(tr(status)));

        let width = WIDTH - 2. * PAD - 18.;
        let grid = FlippedView::new(mtm, cg_rect(Rect::new(0., 0., WIDTH-18., 100.)));
        let mut y = 2.;
        let mut focus = None;
        if review.is_empty() {
            label(mtm, &grid, tr(Msg::ReviewEmpty), Rect::new(PAD, y, width, 92.));
            y += 96.;
        }
        for (i, thread) in review.threads().iter().enumerate() {
            let active = Some(i) == selected;
            let title = heading(i, thread);
            let frame = Rect::new(PAD, y, width, 28.);
            let row = button(mtm, &title, &self.row_target, frame);
            row.setTag(i as isize);
            row.setBordered(active);
            row.setAlignment(NSTextAlignment::Left);
            row.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            row.setToolTip(Some(&NSString::from_str(&title)));
            grid.addSubview(&row);
            y += 30.;
            if active {
                focus = Some(cg_rect(frame));
                let content = discussion(thread);
                let bounds = Rect::new(PAD+5., y, width-10., 2_000_000.);
                let text = label(mtm, &grid, &content, bounds);
                let h = text.cell().map_or(44., |cell| cell.cellSizeForBounds(cg_rect(bounds)).height.ceil());
                text.setFrame(cg_rect(Rect::new(PAD+5., y, width-10., h)));
                y += h + 12.;
            } else {
                let excerpt = thread.comment.text.lines().next().unwrap_or_default();
                let preview = button(mtm, excerpt, &self.row_target, Rect::new(PAD+4., y, width-8., 22.));
                preview.setTag(i as isize);
                preview.setBordered(false);
                preview.setAlignment(NSTextAlignment::Left);
                preview.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
                preview.setToolTip(Some(&NSString::from_str(&thread.comment.text)));
                grid.addSubview(&preview);
                y += 32.;
            }
        }
        grid.setFrame(cg_rect(Rect::new(0., 0., WIDTH-18., y)));
        self.scroll.setDocumentView(Some(&grid));
        if let Some(frame) = focus {
            grid.scrollRectToVisible(frame);
        }
    }
}

pub(super) fn notice(state: &State, key: Msg) {
    crate::util::warning_alert(state.mtm, tr(Msg::ReviewTitle), tr(key));
}

pub(super) fn input(
    state: &State, reply: bool, initial: &(String, String), invalid: bool,
) -> Option<(String, String)> {
    let mtm = state.mtm;
    let alert = NSAlert::new(mtm);
    let action = if reply { Msg::ReviewSend } else { Msg::ReviewAdd };
    alert.setMessageText(&NSString::from_str(tr(action)));
    if invalid {
        alert.setInformativeText(&NSString::from_str(tr(Msg::ReviewInvalid)));
    }
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., 390., 204.)));
    label(mtm, &form, tr(Msg::ReviewAuthor), Rect::new(0., 180., 390., 20.));
    let author = NSTextField::textFieldWithString(&NSString::from_str(&initial.0), mtm);
    author.setFrame(cg_rect(Rect::new(0., 150., 390., 26.)));
    author.setUsesSingleLineMode(true);
    author.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::ReviewAuthor))));
    form.addSubview(&author);
    label(mtm, &form, tr(Msg::ReviewBody), Rect::new(0., 122., 390., 20.));
    let frame = cg_rect(Rect::new(0., 0., 390., 116.));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setHasVerticalScroller(true);
    let body = NSTextView::initWithFrame(NSTextView::alloc(mtm), frame);
    body.setRichText(false);
    body.setEditable(true);
    body.setVerticallyResizable(true);
    body.setHorizontallyResizable(false);
    body.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    body.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::ReviewBody))));
    body.setFont(Some(&NSFont::systemFontOfSize(13.)));
    // SAFETY: this container belongs to the editor in the current dialog.
    if let Some(container) = unsafe { body.textContainer() } {
        container.setWidthTracksTextView(true);
    }
    body.setString(&NSString::from_str(&initial.1));
    scroll.setDocumentView(Some(&body));
    form.addSubview(&scroll);
    alert.setAccessoryView(Some(&form));
    alert.window().setInitialFirstResponder(Some(&body));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel))).setKeyEquivalent(&NSString::from_str("\u{1b}"));
    alert.addButtonWithTitle(&NSString::from_str(tr(action)));
    if alert.runModal() != NSAlertSecondButtonReturn || !alert.window().makeFirstResponder(None) {
        return None;
    }
    Some((author.stringValue().to_string(), body.string().to_string()))
}
