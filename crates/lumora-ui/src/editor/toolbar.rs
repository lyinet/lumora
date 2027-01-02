//! The editor toolbar: a titlebar-height strip of `NSVisualEffectView`
//! glass holding the tools (SF Symbols), the palette, stroke widths, the
//! active tool's options and the document actions.
//!
//! The active tool sits on an accent pill that springs between buttons
//! ([`motion::TOOL`]); contextual options cross-fade when the tool changes.
//!
//! When the window is too narrow for everything (the 760 pt minimum is),
//! the trailing items of the leading strip (options, stroke widths, colours,
//! then tools from the end) move into a "…" menu, as decided by
//! [`lumora_core::layout::toolbar_overflow`] on every resize.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use lumora_core::annotate::editor::{Tool, ToolOptions};
use lumora_core::annotate::shape::RedactMode;
use lumora_core::annotate::style::{ArrowHeads, Dash, Fill, StrokeWidth, Style, OPACITY_MAX, OPACITY_MIN, PALETTE};
use lumora_core::annotate::template::{
    AnnotationTemplate, TemplateLibrary, TemplateMenuGroups, TemplateSort, TemplateUsageFilter, TemplateUsageRange,
    MAX_TEMPLATES,
};
use lumora_core::color::Rgb8;
use lumora_core::geometry::Rect;
use lumora_core::i18n::{tr, Msg};
use lumora_core::layout::toolbar_overflow;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAnimatablePropertyContainer, NSAnimationContext, NSAutoresizingMaskOptions, NSButton, NSColor,
    NSControlSize, NSControlStateValueOff, NSControlStateValueOn, NSImage, NSImageSymbolConfiguration, NSMenu,
    NSMenuItem, NSPopUpButton, NSProgressIndicator, NSProgressIndicatorStyle, NSSearchField, NSSegmentSwitchTracking,
    NSSegmentedControl, NSSlider, NSTextField, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView,
};
use objc2_foundation::{NSArray, NSString};
use objc2_quartz_core::CALayer;

use super::views::DragTile;
use super::{templates, TemplateAction};
use crate::tokens::{color, motion, radius, size};
use crate::util::{cg_color, cg_rect, cg_rgb8, spring_scalar, symbol, weight, without_actions, ActionTarget};

/// Everything the toolbar can ask for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ToolbarAction {
    Tool(Tool),
    Color(Rgb8),
    CustomColor,
    Width(StrokeWidth),
    /// Opacity in percent (10–100), from the slider on mouse-up.
    Opacity(u8),
    UseTemplate(AnnotationTemplate),
    UsePersonalTemplate {
        index: usize,
        template: AnnotationTemplate,
    },
    EditTemplate(TemplateAction),
    SortTemplates(TemplateSort),
    ExportTemplates,
    ImportTemplates,
    /// Pop up the styles and templates menu.
    ShapeStyleMenu,
    Fill(Fill),
    Heads(ArrowHeads),
    Dash(Dash),
    /// The contextual checkbox (curved / rounded / background).
    Toggle(bool),
    Redact(RedactMode),
    ApplyCrop,
    ResetCrop,
    Undo,
    Redo,
    Copy,
    Save,
    Versions,
    Review,
    Layers,
    /// Show / hide the beautify panel.
    Beautify,
    /// Open the AI writing menu.
    Ai,
    /// Find and redact sensitive info (⌘⇧R).
    SmartRedact,
    /// The "…" overflow button: pop up the hidden items.
    More,
}

/// One overflowable group of the leading strip.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SlotKind {
    Tool(Tool),
    Swatch(Rgb8),
    Custom,
    Widths,
    Opacity,
    /// The styles and templates menu button.
    ShapeStyle,
    /// The active tool's options (checkbox, redaction mode, crop buttons).
    Options,
}

struct Slot {
    kind: SlotKind,
    views: Vec<Retained<NSView>>,
    /// Width plus the space after it.
    advance: f64,
    x: f64,
}

/// Upcast any view subclass (buttons, segmented controls) to `NSView`.
fn as_view<T: AsRef<NSView> + ?Sized>(v: &T) -> Retained<NSView> {
    use objc2::Message;
    v.as_ref().retain()
}

pub type ToolbarHandler = Rc<dyn Fn(ToolbarAction)>;

pub(crate) fn tool_tip(t: Tool) -> Msg {
    match t {
        Tool::Select => Msg::ToolSelect,
        Tool::Arrow => Msg::ToolArrow,
        Tool::Rect => Msg::ToolRect,
        Tool::Ellipse => Msg::ToolEllipse,
        Tool::Line => Msg::ToolLine,
        Tool::Pen => Msg::ToolPen,
        Tool::Highlighter => Msg::ToolHighlighter,
        Tool::Text => Msg::ToolText,
        Tool::Step => Msg::ToolStep,
        Tool::Redact => Msg::ToolRedact,
        Tool::Spotlight => Msg::ToolSpotlight,
        Tool::Crop => Msg::ToolCrop,
    }
}

/// SF Symbols fall back to similar glyphs on older systems.
fn tool_image(t: Tool) -> Option<Retained<NSImage>> {
    let desc = tr(tool_tip(t));
    symbol(t.symbol(), desc).or_else(|| match t {
        Tool::Redact => symbol("eye.slash", desc),
        Tool::Spotlight => symbol("lightbulb", desc),
        Tool::Highlighter => symbol("pencil.tip", desc),
        _ => symbol("questionmark", desc),
    })
}

pub struct Toolbar {
    pub view: Retained<NSVisualEffectView>,
    tools: Vec<(Tool, Retained<NSButton>)>,
    pill: Retained<CALayer>,
    swatches: Vec<(Rgb8, Retained<NSButton>)>,
    custom: Retained<NSButton>,
    widths: Retained<NSSegmentedControl>,
    opacity: Retained<NSSlider>,
    shape_style: Retained<NSButton>,
    toggle: Retained<NSButton>,
    redact: Retained<NSSegmentedControl>,
    apply_crop: Retained<NSButton>,
    reset_crop: Retained<NSButton>,
    undo: Retained<NSButton>,
    redo: Retained<NSButton>,
    beautify: Retained<NSButton>,
    ai: Retained<NSButton>,
    smart_redact: Retained<NSButton>,
    redact_spinner: Retained<NSProgressIndicator>,
    more: Retained<NSButton>,
    _drag: Retained<DragTile>,
    _targets: Vec<Retained<ActionTarget>>,
    active: Cell<Option<Tool>>,
    pill_x: Cell<f64>,
    on: ToolbarHandler,
    slots: Vec<Slot>,
    /// How many leading slots are visible (the rest are in the "…" menu).
    visible: Cell<usize>,
    /// Width of the trailing (document actions) cluster incl. margins.
    trailing_width: f64,
    /// Last synced state, for the overflow menu's check marks.
    last: Cell<Option<(Tool, Style, ToolOptions)>>,
    last_has_selection: Cell<bool>,
    /// What the style bar styles: the selection's kind, else the tool.
    last_target: Cell<Tool>,
    templates: Rc<RefCell<TemplateLibrary>>,
    /// Survives menu rebuilds in this editor only. Never part of the saved library.
    template_session: TemplateMenuSession,
    menu_targets: RefCell<Vec<Retained<ActionTarget>>>,
}

impl std::fmt::Debug for Toolbar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Toolbar").field("active", &self.active.get()).finish_non_exhaustive()
    }
}

fn glyph_button(
    mtm: MainThreadMarker,
    image: Option<Retained<NSImage>>,
    tip: &str,
    target: &ActionTarget,
) -> Retained<NSButton> {
    // SAFETY: the target outlives the button (kept by the toolbar).
    let b = unsafe {
        match image {
            Some(img) => NSButton::buttonWithImage_target_action(&img, Some(target), Some(ActionTarget::action()), mtm),
            None => NSButton::buttonWithTitle_target_action(
                &NSString::from_str(tip),
                Some(target),
                Some(ActionTarget::action()),
                mtm,
            ),
        }
    };
    b.setBordered(false);
    b.setToolTip(Some(&NSString::from_str(tip)));
    let cfg = NSImageSymbolConfiguration::configurationWithPointSize_weight(15.0, weight::MEDIUM);
    b.setSymbolConfiguration(Some(&cfg));
    b.setContentTintColor(Some(&NSColor::labelColor()));
    b
}

fn plain_button(mtm: MainThreadMarker, title: &str, target: &ActionTarget) -> Retained<NSButton> {
    // SAFETY: the target outlives the button.
    let b = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(title),
            Some(target),
            Some(ActionTarget::action()),
            mtm,
        )
    };
    b.sizeToFit();
    b
}

fn dot(points: f64) -> Option<Retained<NSImage>> {
    let cfg = NSImageSymbolConfiguration::configurationWithPointSize_weight(points, weight::REGULAR);
    symbol("circle.fill", "").and_then(|i| i.imageWithSymbolConfiguration(&cfg))
}

impl Toolbar {
    pub fn new(mtm: MainThreadMarker, width: f64, height: f64, on: ToolbarHandler, drag: Retained<DragTile>) -> Self {
        let frame = Rect::new(0.0, height - size::EDITOR_TOOLBAR_HEIGHT, width, size::EDITOR_TOOLBAR_HEIGHT);
        let view = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), cg_rect(frame));
        view.setMaterial(NSVisualEffectMaterial::Titlebar);
        view.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        view.setState(NSVisualEffectState::FollowsWindowActiveState);
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinYMargin,
        );
        view.setWantsLayer(true);

        let bh = size::EDITOR_TOOL_BUTTON;
        let y = (size::EDITOR_TOOLBAR_HEIGHT - bh) / 2.0;
        let mut targets = Vec::new();
        let mut x = size::EDITOR_TRAFFIC_LIGHTS;

        // Active-tool pill (behind the tool buttons).
        let pill_host = NSView::initWithFrame(
            NSView::alloc(mtm),
            cg_rect(Rect::new(0.0, 0.0, 2000.0, size::EDITOR_TOOLBAR_HEIGHT)),
        );
        pill_host.setWantsLayer(true);
        let pill = CALayer::new();
        pill.setBackgroundColor(Some(&cg_color(color::TOOL_ACTIVE)));
        pill.setCornerRadius(radius::TOOL);
        pill.setCornerCurve(unsafe { objc2_quartz_core::kCACornerCurveContinuous });
        pill.setBounds(cg_rect(Rect::new(0.0, 0.0, bh, bh)));
        pill.setPosition(objc2_core_foundation::CGPoint::new(x + bh / 2.0, size::EDITOR_TOOLBAR_HEIGHT / 2.0));
        if let Some(l) = pill_host.layer() {
            l.addSublayer(&pill);
        }
        view.addSubview(&pill_host);

        let mut tools = Vec::new();
        let mut slots: Vec<Slot> = Vec::new();
        let mut slot = |kind: SlotKind, views: Vec<Retained<NSView>>, x: f64| {
            slots.push(Slot { kind, views, advance: 0.0, x });
        };
        for t in Tool::ALL {
            let h = on.clone();
            let target = ActionTarget::new(mtm, move |_| h(ToolbarAction::Tool(t)));
            let b = glyph_button(mtm, tool_image(t), tr(tool_tip(t)), &target);
            b.setFrame(cg_rect(Rect::new(x, y, bh, bh)));
            view.addSubview(&b);
            slot(SlotKind::Tool(t), vec![as_view(&b)], x);
            tools.push((t, b));
            targets.push(target);
            x += bh + size::EDITOR_TOOL_GAP;
        }
        x += 12.0;

        // Palette.
        let sw = size::EDITOR_SWATCH;
        let mut swatches = Vec::new();
        for c in PALETTE {
            let h = on.clone();
            let target = ActionTarget::new(mtm, move |_| h(ToolbarAction::Color(c)));
            let b = plain_button(mtm, "", &target);
            b.setBordered(false);
            b.setFrame(cg_rect(Rect::new(x, (size::EDITOR_TOOLBAR_HEIGHT - sw) / 2.0, sw, sw)));
            b.setWantsLayer(true);
            if let Some(l) = b.layer() {
                l.setBackgroundColor(Some(&cg_rgb8(c, 1.0)));
                l.setCornerRadius(sw / 2.0);
                l.setBorderColor(Some(&cg_color(color::HAIRLINE.with_alpha(0.35))));
                l.setBorderWidth(0.5);
            }
            view.addSubview(&b);
            slot(SlotKind::Swatch(c), vec![as_view(&b)], x);
            swatches.push((c, b));
            targets.push(target);
            x += sw + 6.0;
        }
        let h = on.clone();
        let target = ActionTarget::new(mtm, move |_| h(ToolbarAction::CustomColor));
        let custom = glyph_button(mtm, symbol("paintpalette", tr(Msg::CustomColor)), tr(Msg::CustomColor), &target);
        custom.setFrame(cg_rect(Rect::new(x, y, bh, bh)));
        view.addSubview(&custom);
        slot(SlotKind::Custom, vec![as_view(&custom)], x);
        targets.push(target);
        x += bh + 10.0;

        // Stroke widths.
        let images: Vec<Retained<NSImage>> = [5.0, 8.0, 12.0].iter().filter_map(|p| dot(*p)).collect();
        let h = on.clone();
        let target = ActionTarget::new(mtm, move |sender: &AnyObject| {
            if let Some(seg) = sender.downcast_ref::<NSSegmentedControl>() {
                let i = seg.selectedSegment().clamp(0, 2) as usize;
                h(ToolbarAction::Width(StrokeWidth::ALL[i]));
            }
        });
        // SAFETY: target kept alive by the toolbar.
        let widths = unsafe {
            if images.len() == 3 {
                NSSegmentedControl::segmentedControlWithImages_trackingMode_target_action(
                    &NSArray::from_retained_slice(&images),
                    NSSegmentSwitchTracking::SelectOne,
                    Some(&target),
                    Some(ActionTarget::action()),
                    mtm,
                )
            } else {
                let labels: Vec<Retained<NSString>> = ["S", "M", "L"].iter().map(|s| NSString::from_str(s)).collect();
                NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                    &NSArray::from_retained_slice(&labels),
                    NSSegmentSwitchTracking::SelectOne,
                    Some(&target),
                    Some(ActionTarget::action()),
                    mtm,
                )
            }
        };
        for (i, m) in [Msg::StrokeThin, Msg::StrokeMedium, Msg::StrokeThick].iter().enumerate() {
            widths.setToolTip_forSegment(Some(&NSString::from_str(tr(*m))), i as isize);
            widths.setWidth_forSegment(26.0, i as isize);
        }
        widths.sizeToFit();
        let wf = widths.frame();
        widths.setFrame(cg_rect(Rect::new(
            x,
            (size::EDITOR_TOOLBAR_HEIGHT - wf.size.height) / 2.0,
            wf.size.width,
            wf.size.height,
        )));
        view.addSubview(&widths);
        slot(SlotKind::Widths, vec![as_view(&widths)], x);
        targets.push(target);
        x += wf.size.width + 10.0;

        // Opacity. Not continuous: one undo step per adjustment, not one per
        // pixel of slider travel.
        let h = on.clone();
        let target = ActionTarget::new(mtm, move |sender: &AnyObject| {
            if let Some(s) = sender.downcast_ref::<NSSlider>() {
                h(ToolbarAction::Opacity(s.doubleValue().round().clamp(0.0, 100.0) as u8));
            }
        });
        // SAFETY: target kept alive by the toolbar.
        let opacity = unsafe {
            NSSlider::sliderWithValue_minValue_maxValue_target_action(
                f64::from(OPACITY_MAX),
                f64::from(OPACITY_MIN),
                f64::from(OPACITY_MAX),
                Some(&target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        opacity.setControlSize(NSControlSize::Small);
        opacity.setContinuous(false);
        opacity.setToolTip(Some(&NSString::from_str(&opacity_tip(OPACITY_MAX))));
        let ow = 64.0;
        opacity.setFrame(cg_rect(Rect::new(x, (size::EDITOR_TOOLBAR_HEIGHT - 20.0) / 2.0, ow, 20.0)));
        view.addSubview(&opacity);
        slot(SlotKind::Opacity, vec![as_view(&opacity)], x);
        targets.push(target);
        x += ow + 8.0;

        // Shape style (fill, …): a menu, so new looks don't widen the bar.
        let h = on.clone();
        let target = ActionTarget::new(mtm, move |_| h(ToolbarAction::ShapeStyleMenu));
        let shape_style =
            glyph_button(mtm, symbol("slider.horizontal.3", tr(Msg::ShapeStyle)), tr(Msg::ShapeStyle), &target);
        shape_style.setFrame(cg_rect(Rect::new(x, y, bh, bh)));
        view.addSubview(&shape_style);
        slot(SlotKind::ShapeStyle, vec![as_view(&shape_style)], x);
        targets.push(target);
        x += bh + 12.0;

        // Contextual options: one checkbox, the redaction mode, or crop buttons.
        let h = on.clone();
        let target = ActionTarget::new(mtm, move |sender: &AnyObject| {
            let on = sender.downcast_ref::<NSButton>().is_some_and(|b| b.state() == NSControlStateValueOn);
            h(ToolbarAction::Toggle(on));
        });
        // SAFETY: target kept alive by the toolbar.
        let toggle = unsafe {
            NSButton::checkboxWithTitle_target_action(
                &NSString::from_str(tr(Msg::OptionBackground)),
                Some(&target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        toggle.sizeToFit();
        let tf = toggle.frame();
        toggle.setFrame(cg_rect(Rect::new(
            x,
            (size::EDITOR_TOOLBAR_HEIGHT - tf.size.height) / 2.0,
            120.0,
            tf.size.height,
        )));
        view.addSubview(&toggle);
        targets.push(target);

        let h = on.clone();
        let target = ActionTarget::new(mtm, move |sender: &AnyObject| {
            if let Some(seg) = sender.downcast_ref::<NSSegmentedControl>() {
                h(ToolbarAction::Redact(if seg.selectedSegment() == 1 {
                    RedactMode::Blur
                } else {
                    RedactMode::Pixelate
                }));
            }
        });
        let labels: Vec<Retained<NSString>> =
            [Msg::OptionPixelate, Msg::OptionBlur].iter().map(|m| NSString::from_str(tr(*m))).collect();
        // SAFETY: target kept alive by the toolbar.
        let redact = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &NSArray::from_retained_slice(&labels),
                NSSegmentSwitchTracking::SelectOne,
                Some(&target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        redact.sizeToFit();
        let rf = redact.frame();
        redact.setFrame(cg_rect(Rect::new(
            x,
            (size::EDITOR_TOOLBAR_HEIGHT - rf.size.height) / 2.0,
            rf.size.width,
            rf.size.height,
        )));
        view.addSubview(&redact);
        targets.push(target);

        let h = on.clone();
        let target = ActionTarget::new(mtm, move |_| h(ToolbarAction::ApplyCrop));
        let apply_crop = plain_button(mtm, tr(Msg::ApplyCrop), &target);
        let af = apply_crop.frame();
        apply_crop.setFrame(cg_rect(Rect::new(
            x,
            (size::EDITOR_TOOLBAR_HEIGHT - af.size.height) / 2.0,
            af.size.width,
            af.size.height,
        )));
        view.addSubview(&apply_crop);
        targets.push(target);
        let h = on.clone();
        let target = ActionTarget::new(mtm, move |_| h(ToolbarAction::ResetCrop));
        let reset_crop = plain_button(mtm, tr(Msg::ResetCrop), &target);
        let rcf = reset_crop.frame();
        reset_crop.setFrame(cg_rect(Rect::new(
            x + af.size.width + 6.0,
            (size::EDITOR_TOOLBAR_HEIGHT - rcf.size.height) / 2.0,
            rcf.size.width,
            rcf.size.height,
        )));
        view.addSubview(&reset_crop);
        targets.push(target);
        let options_w = 120.0_f64.max(rf.size.width).max(af.size.width + 6.0 + rcf.size.width);
        slot(
            SlotKind::Options,
            vec![as_view(&toggle), as_view(&redact), as_view(&apply_crop), as_view(&reset_crop)],
            x,
        );
        drop(slot);
        let end = x + options_w;
        for i in 0..slots.len() {
            let next = slots.get(i + 1).map_or(end, |n| n.x);
            slots[i].advance = next - slots[i].x;
        }

        // The "…" overflow button (placed by `fit`).
        let h = on.clone();
        let target = ActionTarget::new(mtm, move |_| h(ToolbarAction::More));
        let more = glyph_button(mtm, symbol("ellipsis.circle", tr(Msg::ToolbarMore)), tr(Msg::ToolbarMore), &target);
        more.setFrame(cg_rect(Rect::new(x, y, bh, bh)));
        more.setHidden(true);
        view.addSubview(&more);
        targets.push(target);

        // Document actions, anchored to the trailing edge.
        let right = Cell::new(width - 12.0);
        drag.setFrame(cg_rect(Rect::new(right.get() - bh, y, bh, bh)));
        drag.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
        drag.setToolTip(Some(&NSString::from_str(tr(Msg::DragImage))));
        view.addSubview(&drag);
        right.set(right.get() - bh - 4.0);
        let trailing = |sym: &str, msg: Msg, action: ToolbarAction, targets: &mut Vec<Retained<ActionTarget>>| {
            let h = on.clone();
            let target = ActionTarget::new(mtm, move |_| h(action));
            let b = glyph_button(mtm, symbol(sym, tr(msg)), tr(msg), &target);
            b.setFrame(cg_rect(Rect::new(right.get() - bh, y, bh, bh)));
            b.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
            view.addSubview(&b);
            targets.push(target);
            right.set(right.get() - bh - size::EDITOR_TOOL_GAP);
            b
        };
        let _save = trailing("square.and.arrow.down", Msg::SaveImage, ToolbarAction::Save, &mut targets);
        let _review = trailing("bubble.left.and.bubble.right", Msg::ReviewTitle, ToolbarAction::Review, &mut targets);
        let _layers = trailing("square.3.layers.3d", Msg::LayersTitle, ToolbarAction::Layers, &mut targets);
        let _versions = trailing("clock.arrow.circlepath", Msg::VersionsTitle, ToolbarAction::Versions, &mut targets);
        let _copy = trailing("doc.on.doc", Msg::CopyImage, ToolbarAction::Copy, &mut targets);
        right.set(right.get() - 8.0);
        let beautify = trailing("wand.and.stars", Msg::Beautify, ToolbarAction::Beautify, &mut targets);
        if beautify.image().is_none() {
            if let Some(img) = symbol("sparkles", tr(Msg::Beautify)) {
                beautify.setImage(Some(&img));
                beautify.setTitle(&NSString::new());
            }
        }
        beautify.setWantsLayer(true);
        if let Some(l) = beautify.layer() {
            l.setCornerRadius(radius::TOOL);
        }
        let ai = trailing("sparkles", Msg::AiMenuTip, ToolbarAction::Ai, &mut targets);
        if ai.image().is_none() {
            if let Some(img) = symbol("text.bubble", tr(Msg::AiMenu)) {
                ai.setImage(Some(&img));
                ai.setTitle(&NSString::new());
            }
        }
        ai.setEnabled(false);
        ai.setToolTip(Some(&NSString::from_str(tr(Msg::AiMenuDisabledTip))));
        let spinner_frame = Rect::new(right.get() - bh / 2.0 - 8.0, y + (bh - 16.0) / 2.0, 16.0, 16.0);
        let redact_spinner =
            NSProgressIndicator::initWithFrame(NSProgressIndicator::alloc(mtm), cg_rect(spinner_frame));
        redact_spinner.setStyle(NSProgressIndicatorStyle::Spinning);
        redact_spinner.setControlSize(NSControlSize::Small);
        redact_spinner.setDisplayedWhenStopped(false);
        redact_spinner.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
        view.addSubview(&redact_spinner);
        let smart_redact = trailing("eye.slash.circle", Msg::ToolSmartRedact, ToolbarAction::SmartRedact, &mut targets);
        if smart_redact.image().is_none() {
            if let Some(img) = symbol("eye.slash", tr(Msg::ToolSmartRedact)) {
                smart_redact.setImage(Some(&img));
                smart_redact.setTitle(&NSString::new());
            }
        }
        right.set(right.get() - 8.0);
        let redo = trailing("arrow.uturn.forward", Msg::Redo, ToolbarAction::Redo, &mut targets);
        let undo = trailing("arrow.uturn.backward", Msg::Undo, ToolbarAction::Undo, &mut targets);
        let trailing_width = width - right.get();

        let toolbar = Toolbar {
            view,
            tools,
            pill,
            swatches,
            custom,
            widths,
            opacity,
            shape_style,
            toggle,
            redact,
            apply_crop,
            reset_crop,
            undo,
            redo,
            beautify,
            ai,
            smart_redact,
            redact_spinner,
            more,
            _drag: drag,
            _targets: targets,
            active: Cell::new(None),
            pill_x: Cell::new(size::EDITOR_TRAFFIC_LIGHTS + bh / 2.0),
            on,
            slots,
            visible: Cell::new(usize::MAX),
            trailing_width,
            last: Cell::new(None),
            last_has_selection: Cell::new(false),
            last_target: Cell::new(Tool::default()),
            templates: Rc::default(),
            template_session: TemplateMenuSession::default(),
            menu_targets: RefCell::new(Vec::new()),
        };
        toolbar.fit(width);
        toolbar
    }

    /// Re-flow for a new toolbar `width`: move what doesn't fit into "…".
    pub fn fit(&self, width: f64) {
        let start = size::EDITOR_TRAFFIC_LIGHTS;
        let available = width - self.trailing_width - 8.0 - start;
        let advances: Vec<f64> = self.slots.iter().map(|s| s.advance).collect();
        let more_w = size::EDITOR_TOOL_BUTTON + 6.0;
        let n = toolbar_overflow(&advances, available, more_w);
        if self.visible.replace(n) == n {
            return;
        }
        for (i, s) in self.slots.iter().enumerate() {
            if s.kind != SlotKind::Options {
                for v in &s.views {
                    v.setHidden(i >= n);
                }
            }
        }
        let overflow = n < self.slots.len();
        self.more.setHidden(!overflow);
        if overflow {
            let x = self.slots[n].x;
            let f = self.more.frame();
            self.more.setFrame(cg_rect(Rect::new(x, f.origin.y, f.size.width, f.size.height)));
        }
        self.sync_overflowed();
    }

    fn slot_visible(&self, kind: SlotKind) -> bool {
        self.slots.iter().position(|s| s.kind == kind).is_some_and(|i| i < self.visible.get())
    }

    /// Re-apply what depends on which slots are visible: the options and
    /// the pill (hidden when the active tool is in the menu).
    fn sync_overflowed(&self) {
        if let Some((tool, _, options)) = self.last.get() {
            self.sync_options(tool, options);
        }
        let pill_shown = self.active.get().map_or(true, |t| self.slot_visible(SlotKind::Tool(t)));
        without_actions(|| self.pill.setHidden(!pill_shown));
    }

    pub fn set_annotation_templates(&self, saved: TemplateLibrary) {
        self.template_session.refresh(&self.templates.borrow(), &saved);
        self.templates.replace(saved);
    }

    pub fn annotation_templates(&self) -> TemplateLibrary {
        self.templates.borrow().clone()
    }

    pub(super) fn template_groups(&self) -> TemplateMenuGroups {
        self.template_session.groups(&self.templates.borrow())
    }

    pub(super) fn search_templates(&self, mtm: MainThreadMarker, current: Option<AnnotationTemplate>) {
        let initial = self.template_session.query.borrow().clone();
        if let Some(query) = templates::search(mtm, &initial) {
            self.template_session.query.replace(query);
            self.show_style_menu(current);
        }
    }

    fn begin_menu(&self) {
        self.template_session.invalidate();
        // Keep the same civil-day boundaries through tracking and any modal,
        // then refresh them on every open (including the overflow menu).
        let usage = &self.template_session.usage;
        usage.set(TemplateUsageFilter::new(
            usage.get().range,
            std::time::SystemTime::now(),
            crate::history_window::local_calendar(),
        ));
        self.menu_targets.borrow_mut().clear();
    }

    fn menu_item(
        &self,
        mtm: MainThreadMarker,
        title: &str,
        image: Option<Retained<NSImage>>,
        checked: bool,
        action: ToolbarAction,
    ) -> Retained<NSMenuItem> {
        let on = self.on.clone();
        let target = if matches!(
            action,
            ToolbarAction::UsePersonalTemplate { .. }
                | ToolbarAction::EditTemplate(_)
                | ToolbarAction::SortTemplates(_)
                | ToolbarAction::ImportTemplates
                | ToolbarAction::ExportTemplates
        ) {
            let anchor = self.shape_style.clone();
            let dispatch = self.template_session.action_handler(self.templates.clone(), action, on, move || {
                if let Some(window) = anchor.window() {
                    templates::show_stale(mtm, &window);
                }
            });
            ActionTarget::new(mtm, move |_| dispatch())
        } else {
            ActionTarget::new(mtm, move |_| on(action))
        };
        // SAFETY: menu_targets keeps the target alive throughout menu tracking.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(title),
                Some(ActionTarget::action()),
                &NSString::new(),
            )
        };
        unsafe { item.setTarget(Some(&target)) };
        let help = match action {
            ToolbarAction::EditTemplate(TemplateAction::Duplicate(_)) => Some(Msg::TemplateDuplicateHelp),
            ToolbarAction::ExportTemplates => Some(Msg::TemplateExportHelp),
            ToolbarAction::ImportTemplates => Some(Msg::TemplateImportHelp),
            _ => None,
        };
        if let Some(msg) = help {
            item.setToolTip(Some(&NSString::from_str(tr(msg))));
        }
        if let Some(image) = image {
            item.setImage(Some(&image));
        }
        item.setState(if checked { NSControlStateValueOn } else { NSControlStateValueOff });
        self.menu_targets.borrow_mut().push(target);
        item
    }

    /// Both toolbar layouts share the search field, sort choices and source-bound actions.
    fn style_items(
        &self,
        mtm: MainThreadMarker,
        (title, entries): StyleSection,
        indent: isize,
    ) -> Vec<Retained<NSMenuItem>> {
        let rows = entries.into_iter().map(|(name, checked, action)| {
            let item = self.menu_item(mtm, &name, template_swatch(action), checked, action);
            item.setIndentationLevel(indent);
            (action, item)
        });
        if title != Msg::TemplatePersonal {
            return rows.map(|(_, item)| item).collect();
        }

        let saved = self.annotation_templates();
        let mut headers = Vec::new();
        let empty = menu_label(mtm, Msg::TemplateNoMatches, indent);
        // Keep sorting available even when the search has no matches.
        let mut items = vec![menu_label(mtm, Msg::TemplateSortBy, indent)];
        for (order, label) in TEMPLATE_SORTS {
            let item =
                self.menu_item(mtm, tr(label), None, saved.sort_order() == order, ToolbarAction::SortTemplates(order));
            item.setIndentationLevel(indent + 1);
            items.push(item);
        }
        items.push(NSMenuItem::separatorItem(mtm));
        items.push(empty.clone());
        let rows: Vec<_> = rows.collect();
        let mut in_results = true;
        for (action, item) in &rows {
            if let ToolbarAction::UsePersonalTemplate { template, .. } = action {
                let tool = template.tool();
                if headers.last().map(|(last, _)| *last) != Some(tool) {
                    let header = menu_label(mtm, tool_tip(tool), indent);
                    items.push(header.clone());
                    headers.push((tool, header));
                }
                item.setIndentationLevel(indent + 1);
            } else if in_results {
                items.push(NSMenuItem::separatorItem(mtm));
                in_results = false;
            }
            items.push(item.clone());
        }

        // Hide rows in place so typing never replaces the active field or
        // rebinds an action to a position in the filtered list.
        let controls = self.template_search_items(mtm, saved.menu_tools(), move |text, tool, pinned_only, usage| {
            let (groups, count, range_counts) = template_results(&saved, text, tool, pinned_only, usage);
            // A search can hide the first row without hiding the entire tool.
            for (kind, header) in &headers {
                header.setHidden(groups.indices_for_tool(&saved, *kind).next().is_none());
            }
            if groups.is_empty() {
                let message = template_empty_message(&saved, tool, pinned_only, range_counts[0]);
                empty.setTitle(&NSString::from_str(tr(message)));
            }
            empty.setHidden(!groups.is_empty());
            for (action, item) in &rows {
                if *action == ToolbarAction::EditTemplate(TemplateAction::Rename) {
                    item.setTitle(&NSString::from_str(&template_rename_title(&groups, &saved)));
                }
                item.setHidden(!template_action_visible(*action, &groups, &saved));
            }
            (count, range_counts)
        });
        items.splice(0..0, controls);
        items
    }

    fn template_search_items(
        &self,
        mtm: MainThreadMarker,
        tools: Vec<Tool>,
        filter: impl Fn(&str, Option<Tool>, bool, TemplateUsageFilter) -> (Option<String>, [usize; 4]) + 'static,
    ) -> [Retained<NSMenuItem>; 2] {
        let margin = 10.0;
        // Keep the checkbox available even with no pins, and size the row for
        // the localized count before the first filter is applied.
        let label = NSString::from_str(tr(Msg::TemplatePinnedOnly));
        let help = NSString::from_str(tr(Msg::TemplatePinnedOnlyHelp));
        // SAFETY: the shared target is installed below before the menu opens.
        let pins = unsafe { NSButton::checkboxWithTitle_target_action(&label, None, None, mtm) };
        pins.setAccessibilityHelp(Some(&help));
        pins.setToolTip(Some(&help));
        pins.sizeToFit();
        let check_size = pins.frame().size;
        let count_x = margin + check_size.width + 12.0;
        let longest = lumora_core::i18n::trf(Msg::TemplateResultCount, &[&MAX_TEMPLATES, &MAX_TEMPLATES]);
        let count = NSTextField::labelWithString(&NSString::from_str(&longest), mtm);
        count.sizeToFit();
        let field_width = 210.0_f64.max(count_x - margin + count.frame().size.width);
        let frame = Rect::new(margin, 68.0, field_width, 24.0);
        let field = NSSearchField::initWithFrame(NSSearchField::alloc(mtm), cg_rect(frame));
        let label = NSString::from_str(tr(Msg::TemplateSearch));
        let help = NSString::from_str(tr(Msg::TemplateSearchHelp));
        field.setPlaceholderString(Some(&label));
        field.setAccessibilityLabel(Some(&label));
        field.setAccessibilityHelp(Some(&help));
        field.setToolTip(Some(&help));
        field.setStringValue(&NSString::from_str(&self.template_session.query.borrow()));
        field.setSendsWholeSearchString(false);
        field.setSendsSearchStringImmediately(true);
        field.setMaximumRecents(0);
        field.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);

        let popup = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            cg_rect(Rect::new(margin, 35.0, field_width, 26.0)),
            false,
        );
        let label = NSString::from_str(tr(Msg::TemplateFilterByTool));
        popup.setAccessibilityLabel(Some(&label));
        popup.setToolTip(Some(&label));
        popup.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        let choices: Vec<_> = std::iter::once(None).chain(tools.into_iter().map(Some)).collect();
        for tool in &choices {
            let title = tool.map_or(Msg::TemplateAllTools, tool_tip);
            popup.addItemWithTitle(&NSString::from_str(tr(title)));
        }
        let selected = choices.iter().position(|&choice| choice == self.template_session.tool.get()).unwrap_or(0);
        popup.selectItemAtIndex(selected as isize);
        popup.setEnabled(choices.len() > 1);

        let filter_button = |title, help: Option<Msg>| {
            let title = NSString::from_str(tr(title));
            // SAFETY: no action until the shared search target is installed below.
            let button = unsafe { NSButton::buttonWithTitle_target_action(&title, None, None, mtm) };
            if let Some(help) = help {
                let help = NSString::from_str(tr(help));
                button.setAccessibilityHelp(Some(&help));
                button.setToolTip(Some(&help));
            }
            button.sizeToFit();
            button
        };
        let clear = filter_button(Msg::TemplateClearSearch, Some(Msg::TemplateClearSearchHelp));
        let reset = filter_button(Msg::TemplateShowAllTools, None);
        let clear_all = filter_button(Msg::TemplateClearFilters, Some(Msg::TemplateClearFiltersHelp));
        let x = margin + field_width + 6.0;
        let width = clear.frame().size.width.max(reset.frame().size.width).max(clear_all.frame().size.width);
        for (button, y) in [(&clear, 64.0), (&reset, 32.0), (&clear_all, 0.0)] {
            let height = button.frame().size.height;
            button.setFrame(cg_rect(Rect::new(x, y + (32.0 - height) / 2.0, width, height)));
            button.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
        }
        let label = NSString::from_str(tr(Msg::TemplateLastUsed));
        let help = NSString::from_str(tr(Msg::TemplateUsageHelp));
        let usage_label = NSTextField::labelWithString(&label, mtm);
        usage_label.sizeToFit();
        let size = usage_label.frame().size;
        usage_label.setFrame(cg_rect(Rect::new(margin, (32.0 - size.height) / 2.0, size.width, size.height)));
        let left = margin + size.width + 12.0;
        let usage_popup = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            cg_rect(Rect::new(left, 3.0, x + width - left, 26.0)),
            false,
        );
        usage_popup.setAccessibilityLabel(Some(&label));
        usage_popup.setAccessibilityHelp(Some(&help));
        usage_popup.setToolTip(Some(&help));
        usage_popup.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);

        let frame = Rect::new(0.0, 0.0, x + width + margin, 96.0);
        let view = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(frame));
        view.addSubview(&field);
        view.addSubview(&clear);
        view.addSubview(&popup);
        view.addSubview(&reset);
        view.addSubview(&usage_label);
        view.addSubview(&usage_popup);
        let search = NSMenuItem::new(mtm);
        search.setView(Some(&view));

        pins.setFrame(cg_rect(Rect::new(
            margin,
            (32.0 - check_size.height) / 2.0,
            check_size.width,
            check_size.height,
        )));
        count.setFrame(cg_rect(Rect::new(count_x, 6.0, margin + field_width - count_x, 20.0)));
        count.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        let frame = Rect::new(0.0, 0.0, x + width + margin, 32.0);
        let row = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(frame));
        row.addSubview(&pins);
        row.addSubview(&count);
        row.addSubview(&clear_all);
        let summary = NSMenuItem::new(mtm);
        summary.setView(Some(&row));

        let input = field.clone();
        let picker = popup.clone();
        let clear_button = clear.clone();
        let reset_button = reset.clone();
        let clear_filters = clear_all.clone();
        let pin_filter = pins.clone();
        let usage_picker = usage_popup.clone();
        let previous_counts = Cell::new(None);
        let update = self.template_session.filter_handler(move |text, selected, pinned_only, usage| {
            // Avoid rewriting a live search field while the user is typing.
            if text.is_empty() && !input.stringValue().is_empty() {
                input.setStringValue(&NSString::new());
            }
            if selected.is_none() && picker.indexOfSelectedItem() != 0 {
                picker.selectItemAtIndex(0);
            }
            clear_button.setEnabled(!text.is_empty());
            reset_button.setHidden(selected.is_none());
            pin_filter.setState(if pinned_only { NSControlStateValueOn } else { NSControlStateValueOff });
            let (title, counts) = filter(text, selected, pinned_only, usage);
            // Only other filters change these counts. Leave the popup intact
            // while processing a selection from its own menu.
            if previous_counts.replace(Some(counts)) != Some(counts) {
                usage_picker.removeAllItems();
                for (range, n) in TemplateUsageRange::ALL.into_iter().zip(counts) {
                    usage_picker.addItemWithTitle(&NSString::from_str(&template_usage_title(range, n)));
                }
            }
            let index = TemplateUsageRange::ALL.iter().position(|&r| r == usage.range).unwrap_or(0) as isize;
            if usage_picker.indexOfSelectedItem() != index {
                usage_picker.selectItemAtIndex(index);
            }
            count.setStringValue(&NSString::from_str(title.as_deref().unwrap_or_default()));
            count.setHidden(title.is_none());
            clear_filters.setHidden(title.is_none());
        });
        let clear_name = clear.clone();
        let clear_tool = reset.clone();
        let clear_filters = clear_all.clone();
        let pin_filter = pins.clone();
        let usage_control = usage_popup.clone();
        let target = ActionTarget::new(mtm, move |sender| {
            if let Some(input) = sender.downcast_ref::<NSSearchField>() {
                update(TemplateFilterChange::Search(input.stringValue().to_string()));
            } else if let Some(picker) = sender.downcast_ref::<NSPopUpButton>() {
                let index = picker.indexOfSelectedItem() as usize;
                if std::ptr::eq(picker, &*usage_control) {
                    if let Some(&range) = TemplateUsageRange::ALL.get(index) {
                        update(TemplateFilterChange::Usage(range));
                    }
                } else if let Some(&tool) = choices.get(index) {
                    update(TemplateFilterChange::SelectTool(tool));
                }
            } else if let Some(button) = sender.downcast_ref::<NSButton>() {
                if std::ptr::eq(button, &*clear_name) {
                    update(TemplateFilterChange::Search(String::new()));
                } else if std::ptr::eq(button, &*clear_tool) {
                    update(TemplateFilterChange::SelectTool(None));
                } else if std::ptr::eq(button, &*pin_filter) {
                    update(TemplateFilterChange::PinnedOnly(button.state() == NSControlStateValueOn));
                } else if std::ptr::eq(button, &*clear_filters) {
                    update(TemplateFilterChange::Clear);
                }
            }
        });
        // SAFETY: the search target lives as long as the other menu targets.
        unsafe {
            field.setTarget(Some(&target));
            field.setAction(Some(ActionTarget::action()));
            for picker in [&popup, &usage_popup] {
                picker.setTarget(Some(&target));
                picker.setAction(Some(ActionTarget::action()));
            }
            for button in [&clear, &reset, &pins, &clear_all] {
                button.setTarget(Some(&target));
                button.setAction(Some(ActionTarget::action()));
            }
        }
        self.menu_targets.borrow_mut().push(target);
        [search, summary]
    }

    /// Pop up the overflow menu under "…" with the hidden items.
    pub fn show_overflow_menu(&self, current: Option<AnnotationTemplate>) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let (tool, style, options) = match self.last.get() {
            Some(l) => l,
            None => return,
        };
        let n = self.visible.get();
        if n >= self.slots.len() {
            return;
        }
        self.begin_menu();
        let item = |title: &str, image, checked, action| self.menu_item(mtm, title, image, checked, action);
        let submenu = |title: &str, items: Vec<Retained<NSMenuItem>>| {
            let parent = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(title),
                    None,
                    &NSString::new(),
                )
            };
            let sub = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
            sub.setAutoenablesItems(false);
            for i in &items {
                sub.addItem(i);
            }
            parent.setSubmenu(Some(&sub));
            parent
        };
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(tr(Msg::ToolbarMore)));
        menu.setAutoenablesItems(false);
        let hidden: Vec<SlotKind> = self.slots[n..].iter().map(|s| s.kind).collect();
        let crop = tool == Tool::Crop;
        let colorful = (tool.uses_color() || self.last_has_selection.get()) && !crop;
        let mut colors = Vec::new();
        let mut section = false;
        for kind in &hidden {
            match *kind {
                SlotKind::Tool(t) => {
                    menu.addItem(&item(tr(tool_tip(t)), tool_image(t), t == tool, ToolbarAction::Tool(t)));
                    section = true;
                }
                SlotKind::Swatch(c) => {
                    let title = format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b);
                    colors.push(item(
                        &title,
                        Some(crate::icon::swatch_image(c, 14.0)),
                        style.color == c,
                        ToolbarAction::Color(c),
                    ));
                }
                SlotKind::Custom => {
                    colors.push(item(
                        tr(Msg::CustomColor),
                        symbol("paintpalette", tr(Msg::CustomColor)),
                        !PALETTE.contains(&style.color),
                        ToolbarAction::CustomColor,
                    ));
                }
                SlotKind::Widths => {
                    if section {
                        menu.addItem(&NSMenuItem::separatorItem(mtm));
                        section = false;
                    }
                    if !colors.is_empty() {
                        let c = submenu(tr(Msg::ToolbarColor), std::mem::take(&mut colors));
                        c.setEnabled(colorful);
                        menu.addItem(&c);
                    }
                    let msgs = [Msg::StrokeThin, Msg::StrokeMedium, Msg::StrokeThick];
                    let items = StrokeWidth::ALL
                        .iter()
                        .zip(msgs)
                        .map(|(w, m)| item(tr(m), None, style.width == *w, ToolbarAction::Width(*w)))
                        .collect();
                    let w = submenu(tr(Msg::ToolbarStroke), items);
                    w.setEnabled(!crop && tool != Tool::Redact && tool != Tool::Spotlight);
                    menu.addItem(&w);
                }
                SlotKind::ShapeStyle => {
                    for (title, entries) in
                        style_sections(self.last_target.get(), style, current, &self.templates.borrow())
                    {
                        let items = self.style_items(mtm, (title, entries), 0);
                        menu.addItem(&submenu(tr(title), items));
                    }
                }
                SlotKind::Opacity => {
                    let items = OPACITY_PRESETS
                        .iter()
                        .map(|p| item(&format!("{p}%"), None, style.opacity == *p, ToolbarAction::Opacity(*p)))
                        .collect();
                    let o = submenu(tr(Msg::ToolbarOpacity), items);
                    o.setEnabled(colorful);
                    menu.addItem(&o);
                }
                SlotKind::Options => {
                    if section || !colors.is_empty() {
                        menu.addItem(&NSMenuItem::separatorItem(mtm));
                        section = false;
                    }
                    if !colors.is_empty() {
                        let c = submenu(tr(Msg::ToolbarColor), std::mem::take(&mut colors));
                        c.setEnabled(colorful);
                        menu.addItem(&c);
                    }
                    if let Some((m, on)) = toggle_option(tool, options) {
                        menu.addItem(&item(tr(m), None, on, ToolbarAction::Toggle(!on)));
                    }
                    if tool == Tool::Redact {
                        let blur = options.redact == RedactMode::Blur;
                        menu.addItem(&item(
                            tr(Msg::OptionPixelate),
                            None,
                            !blur,
                            ToolbarAction::Redact(RedactMode::Pixelate),
                        ));
                        menu.addItem(&item(tr(Msg::OptionBlur), None, blur, ToolbarAction::Redact(RedactMode::Blur)));
                    }
                    if crop {
                        menu.addItem(&item(tr(Msg::ApplyCrop), None, false, ToolbarAction::ApplyCrop));
                        menu.addItem(&item(tr(Msg::ResetCrop), None, false, ToolbarAction::ResetCrop));
                    }
                }
            }
        }
        if !colors.is_empty() {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            let c = submenu(tr(Msg::ToolbarColor), colors);
            c.setEnabled(colorful);
            menu.addItem(&c);
        }
        // Drop a trailing separator (options for a tool without any).
        let count = menu.numberOfItems();
        if count > 0 && menu.itemAtIndex(count - 1).is_some_and(|i| i.isSeparatorItem()) {
            menu.removeItemAtIndex(count - 1);
        }
        let b = self.more.bounds();
        let at = if self.more.isFlipped() {
            objc2_core_foundation::CGPoint::new(0.0, b.size.height + 4.0)
        } else {
            objc2_core_foundation::CGPoint::new(0.0, -4.0)
        };
        self.template_session.track(|| {
            menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(&self.more));
        });
    }

    /// Pop up styles and templates under the button with a disabled header per
    /// section, then its choices with a check mark on the current one.
    pub fn show_style_menu(&self, current: Option<AnnotationTemplate>) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let Some((_, style, _)) = self.last.get() else { return };
        let sections = style_sections(self.last_target.get(), style, current, &self.templates.borrow());
        if sections.is_empty() {
            return;
        }
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(tr(Msg::ShapeStyle)));
        menu.setAutoenablesItems(false);
        self.begin_menu();
        for (i, section) in sections.into_iter().enumerate() {
            if i > 0 {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            menu.addItem(&menu_label(mtm, section.0, 0));
            for item in self.style_items(mtm, section, 1) {
                menu.addItem(&item);
            }
        }
        // Keyboard search can open this menu even when the button has overflowed.
        let anchor = if self.shape_style.isHidden() { &self.more } else { &self.shape_style };
        let b = anchor.bounds();
        let at = if anchor.isFlipped() {
            objc2_core_foundation::CGPoint::new(0.0, b.size.height + 4.0)
        } else {
            objc2_core_foundation::CGPoint::new(0.0, -4.0)
        };
        self.template_session.track(|| {
            menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(anchor));
        });
    }

    /// Beautify button: accent glyph while beautify is on, a soft pill while
    /// its panel is open.
    pub fn set_beautify_state(&self, open: bool, enabled: bool) {
        let tint = if enabled { crate::util::ns_color(color::ACCENT) } else { NSColor::labelColor() };
        self.beautify.setContentTintColor(Some(&tint));
        without_actions(|| {
            if let Some(l) = self.beautify.layer() {
                let bg = if open { Some(cg_color(color::TOOL_ACTIVE.with_alpha(0.22))) } else { None };
                l.setBackgroundColor(bg.as_deref());
            }
        });
    }

    /// AI writing button: enabled only when AI writing is on in Settings;
    /// the disabled button's tooltip says where to turn it on.
    pub fn set_ai_enabled(&self, enabled: bool) {
        self.ai.setEnabled(enabled);
        let tip = tr(if enabled { Msg::AiMenuTip } else { Msg::AiMenuDisabledTip });
        self.ai.setToolTip(Some(&NSString::from_str(tip)));
    }

    /// Smart Redact button: disabled (with a "working" tooltip) while a
    /// detection runs.
    pub fn set_smart_redact_busy(&self, busy: bool) {
        self.smart_redact.setEnabled(!busy);
        self.smart_redact.setHidden(busy);
        self.redact_spinner.setToolTip(Some(&NSString::from_str(tr(Msg::ToolSmartRedactBusy))));
        // SAFETY: both views remain owned by this toolbar on the main thread.
        unsafe {
            if busy {
                self.redact_spinner.startAnimation(None);
            } else {
                self.redact_spinner.stopAnimation(None);
            }
        }
    }

    /// The AI button (the menu pops up under it).
    pub fn ai_button(&self) -> &NSButton {
        &self.ai
    }

    /// Reflect the editor's state. Animates the tool pill when the tool
    /// changed.
    #[allow(clippy::too_many_arguments)] // one flat snapshot of editor state
    pub fn sync(
        &self,
        tool: Tool,
        style: Style,
        options: ToolOptions,
        can_undo: bool,
        can_redo: bool,
        has_selection: bool,
        target: Tool,
    ) {
        self.last.set(Some((tool, style, options)));
        self.last_has_selection.set(has_selection);
        self.last_target.set(target);
        if self.active.replace(Some(tool)) != Some(tool) {
            if let Some((_, b)) = self.tools.iter().find(|(t, _)| *t == tool) {
                let f = b.frame();
                let to = f.origin.x + f.size.width / 2.0;
                let from = self.pill_x.replace(to);
                spring_scalar(&self.pill, "position.x", from, to, motion::TOOL);
            }
            for (t, b) in &self.tools {
                let tint = if *t == tool { NSColor::whiteColor() } else { NSColor::labelColor() };
                b.setContentTintColor(Some(&tint));
            }
        }
        // Palette selection ring.
        without_actions(|| {
            for (c, b) in &self.swatches {
                if let Some(l) = b.layer() {
                    let selected = *c == style.color;
                    l.setBorderWidth(if selected { 2.5 } else { 0.5 });
                    let ring = if selected { color::ACCENT } else { color::HAIRLINE.with_alpha(0.35) };
                    l.setBorderColor(Some(&cg_color(ring)));
                }
            }
        });
        let custom_selected = !PALETTE.contains(&style.color);
        let tint = if custom_selected { crate::util::ns_rgb8(style.color) } else { NSColor::labelColor() };
        self.custom.setContentTintColor(Some(&tint));
        self.widths.setSelectedSegment(style.width.index() as isize);
        self.opacity.setDoubleValue(f64::from(style.opacity));
        self.opacity.setToolTip(Some(&NSString::from_str(&opacity_tip(style.opacity))));

        let colorful = tool.uses_color() || has_selection;
        let crop = tool == Tool::Crop;
        self.sync_overflowed();
        for (_, b) in &self.swatches {
            b.setEnabled(colorful && !crop);
        }
        self.custom.setEnabled(colorful && !crop);
        self.widths.setEnabled(!crop && tool != Tool::Redact && tool != Tool::Spotlight);
        self.opacity.setEnabled(colorful && !crop);
        // Templates can arm a drawing tool even when this tool has no style
        // controls. Never discard a pending crop by switching via a template.
        self.shape_style.setEnabled(!crop);
        self.undo.setEnabled(can_undo);
        self.redo.setEnabled(can_redo);
    }
}

/// One section of the shape-style menu: its title and (title, checked,
/// action) entries.
type StyleSection = (Msg, Vec<(String, bool, ToolbarAction)>);

const TEMPLATE_SORTS: [(TemplateSort, Msg); 4] = [
    (TemplateSort::Original, Msg::TemplateSortOriginal),
    (TemplateSort::Name, Msg::TemplateSortName),
    (TemplateSort::Recent, Msg::TemplateSortRecent),
    (TemplateSort::MostUsed, Msg::TemplateSortMostUsed),
];

enum TemplateFilterChange {
    Search(String),
    SelectTool(Option<Tool>),
    PinnedOnly(bool),
    Usage(TemplateUsageRange),
    Clear,
}

/// A retained AppKit callback must not change the filters or run a command
/// in a newer menu, even when the same template is still visible.
#[derive(Default)]
struct TemplateMenuSession {
    query: Rc<RefCell<String>>,
    tool: Rc<Cell<Option<Tool>>>,
    pinned_only: Rc<Cell<bool>>,
    usage: Rc<Cell<TemplateUsageFilter>>,
    lifetime: RefCell<Rc<()>>,
    // A pin or usage change can expire the rows while the menu stays open.
    results_lifetime: RefCell<Rc<()>>,
}

impl TemplateMenuSession {
    fn groups(&self, saved: &TemplateLibrary) -> TemplateMenuGroups {
        filtered_template_groups(saved, &self.query.borrow(), self.tool.get(), self.pinned_only.get(), self.usage.get())
            .0
    }

    /// Render once per change, including when clearing all filters together.
    fn filter_handler(
        &self,
        render: impl Fn(&str, Option<Tool>, bool, TemplateUsageFilter) + 'static,
    ) -> impl Fn(TemplateFilterChange) + 'static {
        let active = self.guard();
        let query = self.query.clone();
        let tool = self.tool.clone();
        let pinned_only = self.pinned_only.clone();
        let usage = self.usage.clone();
        render(&query.borrow(), tool.get(), pinned_only.get(), usage.get());
        move |change| {
            if !active() {
                return;
            }
            match change {
                TemplateFilterChange::Search(text) => *query.borrow_mut() = text,
                TemplateFilterChange::SelectTool(selected) => tool.set(selected),
                TemplateFilterChange::PinnedOnly(only) => pinned_only.set(only),
                TemplateFilterChange::Usage(range) => usage.set(usage.get().with_range(range)),
                TemplateFilterChange::Clear => {
                    if !template_filters_active(&query.borrow(), tool.get(), pinned_only.get(), usage.get()) {
                        return;
                    }
                    query.borrow_mut().clear();
                    tool.set(None);
                    pinned_only.set(false);
                    usage.set(usage.get().with_range(TemplateUsageRange::All));
                }
            }
            // Release the borrow before updating live AppKit controls.
            let text = query.borrow().clone();
            render(&text, tool.get(), pinned_only.get(), usage.get());
        }
    }

    fn refresh(&self, previous: &TemplateLibrary, saved: &TemplateLibrary) {
        if previous.entries() == saved.entries() {
            if template_membership_changed(
                template_filter_states(previous),
                saved,
                self.pinned_only.get(),
                self.usage.get(),
            ) {
                // The filter controls and edit targets refer to the old rows.
                // Sorting and exporting still operate on the entire current library.
                self.results_lifetime.replace(Rc::new(()));
            }
            return;
        }
        self.invalidate();
        if self.tool.get().is_some_and(|tool| !saved.menu_tools().contains(&tool)) {
            self.tool.set(None);
        }
    }

    /// AppKit can retain targets beyond the menu tracking loop. Expire their
    /// callbacks on dismissal, even if this window never opens another menu.
    fn track(&self, show: impl FnOnce()) {
        show();
        self.invalidate();
    }

    fn invalidate(&self) {
        self.lifetime.replace(Rc::new(()));
        self.results_lifetime.replace(Rc::new(()));
    }

    fn guard(&self) -> impl Fn() -> bool + 'static {
        let session = Rc::downgrade(&self.results_lifetime.borrow());
        move || session.upgrade().is_some()
    }

    fn action_handler(
        &self,
        templates: Rc<RefCell<TemplateLibrary>>,
        action: ToolbarAction,
        on: ToolbarHandler,
        stale: impl Fn() + 'static,
    ) -> impl Fn() + 'static {
        let still_current = self.action_guard(&templates.borrow(), action);
        move || {
            // Release the borrow before dispatch, which can update every editor.
            let valid = still_current(&templates.borrow());
            if valid {
                on(action);
            } else if matches!(
                action,
                ToolbarAction::EditTemplate(
                    TemplateAction::Duplicate(_) | TemplateAction::SetDefault | TemplateAction::ClearDefault
                ) | ToolbarAction::ImportTemplates
            ) {
                stale();
            }
        }
    }

    fn action_guard(
        &self,
        saved: &TemplateLibrary,
        action: ToolbarAction,
    ) -> impl Fn(&TemplateLibrary) -> bool + 'static {
        let query = self.query.clone();
        let tool = self.tool.clone();
        let pinned_only = self.pinned_only.clone();
        let usage = self.usage.clone();
        // Imports and changes to the single default affect the whole library,
        // including a previous default that may be hidden by the filters.
        let snapshot = matches!(
            action,
            ToolbarAction::ImportTemplates
                | ToolbarAction::EditTemplate(TemplateAction::SetDefault | TemplateAction::ClearDefault)
        )
        .then(|| saved.clone());
        // Only sort commands depend on which order this menu showed as checked.
        let shown_order = matches!(action, ToolbarAction::SortTemplates(_)).then_some(saved.sort_order());
        // A filter can be enabled *after* a different window changes a pin
        // or applies a template. Compare membership by source slot at dispatch.
        let (lifetime, shown_filters) = match action {
            ToolbarAction::SortTemplates(_)
            | ToolbarAction::ExportTemplates
            | ToolbarAction::ImportTemplates
            | ToolbarAction::EditTemplate(TemplateAction::Save(_)) => (&self.lifetime, None),
            _ => (&self.results_lifetime, Some(template_filter_states(saved))),
        };
        let active = Rc::downgrade(&lifetime.borrow());
        let slot = match action {
            ToolbarAction::UsePersonalTemplate { index, .. }
            | ToolbarAction::EditTemplate(TemplateAction::Duplicate(index) | TemplateAction::TogglePinned(index)) => {
                Some(template_slot_guard(saved, index))
            }
            _ => None,
        };
        let pin = match action {
            ToolbarAction::EditTemplate(TemplateAction::TogglePinned(index)) => Some((index, saved.is_pinned(index))),
            _ => None,
        };
        move |current| {
            if active.upgrade().is_none()
                || shown_filters
                    .is_some_and(|shown| template_membership_changed(shown, current, pinned_only.get(), usage.get()))
                || snapshot.as_ref().is_some_and(|saved| saved != current)
                || shown_order.is_some_and(|order| current.sort_order() != order)
                || slot.as_ref().is_some_and(|valid| !valid(current))
                || pin.is_some_and(|(index, pinned)| current.is_pinned(index) != pinned)
            {
                return false;
            }
            let (groups, _) =
                filtered_template_groups(current, &query.borrow(), tool.get(), pinned_only.get(), usage.get());
            template_action_visible(action, &groups, current)
        }
    }
}

/// Another window can replace or remove a row while this menu is open.
/// Compare both the name and style since adjacent templates may look identical.
fn template_slot_guard(saved: &TemplateLibrary, index: usize) -> impl Fn(&TemplateLibrary) -> bool + 'static {
    let shown = saved.entries().get(index).cloned();
    move |current| shown.is_some() && current.entries().get(index) == shown.as_ref()
}

fn template_filter_states(saved: &TemplateLibrary) -> [(bool, Option<u64>); MAX_TEMPLATES] {
    std::array::from_fn(|index| (saved.is_pinned(index), saved.last_used_ms(index)))
}

fn template_membership_changed(
    shown: [(bool, Option<u64>); MAX_TEMPLATES],
    current: &TemplateLibrary,
    pinned_only: bool,
    usage: TemplateUsageFilter,
) -> bool {
    shown.into_iter().enumerate().any(|(i, (pin, last_used))| {
        (pinned_only && current.is_pinned(i) != pin)
            || usage.matches(last_used) != usage.matches(current.last_used_ms(i))
    })
}

fn template_filters_active(query: &str, tool: Option<Tool>, pinned_only: bool, usage: TemplateUsageFilter) -> bool {
    usage.range != TemplateUsageRange::All || pinned_only || tool.is_some() || !query.trim().is_empty()
}

/// Rows, dialogs and delayed commands must agree on the original source slots.
fn filtered_template_groups(
    saved: &TemplateLibrary,
    query: &str,
    tool: Option<Tool>,
    pinned_only: bool,
    usage: TemplateUsageFilter,
) -> (TemplateMenuGroups, [usize; 4]) {
    let mut groups = saved.menu_groups_for_tool(query, tool);
    if pinned_only {
        groups.unpinned.clear();
    }
    let counts = usage.apply(saved, &mut groups);
    (groups, counts)
}

/// Count the same source slots used for the rows, even when every template matches.
fn template_results(
    saved: &TemplateLibrary,
    query: &str,
    tool: Option<Tool>,
    pinned_only: bool,
    usage: TemplateUsageFilter,
) -> (TemplateMenuGroups, Option<String>, [usize; 4]) {
    let (groups, counts) = filtered_template_groups(saved, query, tool, pinned_only, usage);
    let count = template_filters_active(query, tool, pinned_only, usage).then(|| {
        lumora_core::i18n::trf(Msg::TemplateResultCount, &[&groups.indices().count(), &saved.entries().len()])
    });
    (groups, count, counts)
}

/// Called only when no rows remain. If All has hits, only the time
/// range needs to be reset. Otherwise show the underlying filter hint.
fn template_empty_message(saved: &TemplateLibrary, tool: Option<Tool>, pinned_only: bool, all_times: usize) -> Msg {
    if saved.entries().is_empty() {
        Msg::TemplateEmpty
    } else if all_times > 0 {
        Msg::TemplateNoUsageMatches
    } else if pinned_only {
        Msg::TemplateNoPinnedMatches
    } else if tool.is_some() {
        Msg::TemplateNoToolMatches
    } else {
        Msg::TemplateNoMatches
    }
}

fn template_usage_title(range: TemplateUsageRange, count: usize) -> String {
    let msg = match range {
        TemplateUsageRange::All => Msg::TemplateUsageAll,
        TemplateUsageRange::Today => Msg::TemplateUsageToday,
        TemplateUsageRange::Last7Days => Msg::TemplateUsageLast7Days,
        TemplateUsageRange::Earlier => Msg::TemplateUsageEarlier,
    };
    lumora_core::i18n::trf(msg, &[&count])
}

fn template_rename_title(groups: &TemplateMenuGroups, saved: &TemplateLibrary) -> String {
    match groups.only_index() {
        Some(index) => lumora_core::i18n::trf(Msg::TemplateRenameNamed, &[&saved.entries()[index].name]),
        None => tr(Msg::TemplateRename).to_owned(),
    }
}

fn menu_label(mtm: MainThreadMarker, title: Msg, indent: isize) -> Retained<NSMenuItem> {
    // SAFETY: a disabled label has no selector or target.
    let label = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(tr(title)),
            None,
            &NSString::new(),
        )
    };
    label.setEnabled(false);
    label.setIndentationLevel(indent);
    label
}

fn template_action_visible(action: ToolbarAction, groups: &TemplateMenuGroups, saved: &TemplateLibrary) -> bool {
    match action {
        ToolbarAction::UsePersonalTemplate { index, .. }
        | ToolbarAction::EditTemplate(TemplateAction::Duplicate(index) | TemplateAction::TogglePinned(index)) => {
            groups.indices().any(|i| i == index)
        }
        ToolbarAction::EditTemplate(TemplateAction::Rename | TemplateAction::Remove) => !groups.is_empty(),
        ToolbarAction::EditTemplate(TemplateAction::SetDefault) => {
            groups.indices().any(|i| Some(i) != saved.default_index())
        }
        ToolbarAction::EditTemplate(TemplateAction::ClearDefault) => {
            groups.indices().any(|i| Some(i) == saved.default_index())
        }
        ToolbarAction::EditTemplate(TemplateAction::Replace(template)) => {
            groups.indices().any(|i| saved.entries()[i].template != template)
        }
        // Saving, importing and exporting operate on the entire library.
        _ => true,
    }
}

fn template_swatch(action: ToolbarAction) -> Option<Retained<NSImage>> {
    match action {
        ToolbarAction::UseTemplate(template) => Some(crate::icon::swatch_image(template.color(), 14.0)),
        ToolbarAction::UsePersonalTemplate { template, .. } => Some(crate::icon::swatch_image(template.color(), 14.0)),
        _ => None,
    }
}

/// Shared by the pop-up menu and the "…" overflow menu. Build only on
/// opening, so selection changes and edits in other windows are reflected.
fn style_sections(
    target: Tool,
    style: Style,
    current: Option<AnnotationTemplate>,
    saved: &TemplateLibrary,
) -> Vec<StyleSection> {
    let mut out = Vec::new();
    if target.uses_fill() {
        let msgs = [Msg::FillNone, Msg::FillSolid, Msg::FillTranslucent];
        let entries = Fill::ALL
            .iter()
            .zip(msgs)
            .map(|(f, m)| (tr(m).to_owned(), style.fill == *f, ToolbarAction::Fill(*f)))
            .collect();
        out.push((Msg::SectionFill, entries));
    }
    if target == Tool::Arrow {
        let msgs = [Msg::HeadsNone, Msg::HeadsFilled, Msg::HeadsOpen, Msg::HeadsBoth];
        let entries = ArrowHeads::ALL
            .iter()
            .zip(msgs)
            .map(|(h, m)| (tr(m).to_owned(), style.heads == *h, ToolbarAction::Heads(*h)))
            .collect();
        out.push((Msg::SectionHeads, entries));
    }
    if target.uses_dash() {
        let msgs = [Msg::DashSolid, Msg::DashDashed, Msg::DashDotted];
        let entries = Dash::ALL
            .iter()
            .zip(msgs)
            .map(|(d, m)| (tr(m).to_owned(), style.dash == *d, ToolbarAction::Dash(*d)))
            .collect();
        out.push((Msg::SectionLine, entries));
    }
    if target != Tool::Crop {
        let entry = |title, template| (title, current == Some(template), ToolbarAction::UseTemplate(template));
        out.push((
            Msg::AnnotationTemplates,
            AnnotationTemplate::presets().into_iter().map(|(msg, style)| entry(tr(msg).to_owned(), style)).collect(),
        ));
        let mut personal = Vec::new();
        let indices: Vec<_> = saved.menu_groups("").indices_by_tool(saved).collect();
        for &index in &indices {
            let named = &saved.entries()[index];
            let template = named.template;
            let size =
                lumora_core::i18n::trf(Msg::TemplateSizeOpacity, &[&template.size_points(), &template.opacity()]);
            let mut title =
                format!("{} · {} · {size} · {}", named.name, tr(tool_tip(template.tool())), template.color().hex());
            if saved.is_pinned(index) {
                title.push_str(" · ");
                title.push_str(tr(Msg::TemplatePinned));
            }
            if saved.default_index() == Some(index) {
                title.push_str(" · ");
                title.push_str(tr(Msg::TemplateDefault));
            }
            let count = saved.use_count(index);
            if count > 0 {
                title.push_str(" · ");
                title.push_str(&lumora_core::i18n::trf(Msg::TemplateUseCount, &[&count]));
            }
            personal.push((title, current == Some(template), ToolbarAction::UsePersonalTemplate { index, template }));
        }
        let mut edit = |msg, action| personal.push((tr(msg).to_owned(), false, ToolbarAction::EditTemplate(action)));
        if let Some(template) = current {
            if !saved.is_full() {
                edit(Msg::TemplateSave, TemplateAction::Save(template));
            }
            if saved.entries().iter().any(|e| e.template != template) {
                edit(Msg::TemplateReplace, TemplateAction::Replace(template));
            }
        }
        if !saved.entries().is_empty() {
            edit(Msg::TemplateSetDefault, TemplateAction::SetDefault);
            if saved.default_index().is_some() {
                edit(Msg::TemplateClearDefault, TemplateAction::ClearDefault);
            }
            edit(Msg::TemplateRename, TemplateAction::Rename);
            edit(Msg::TemplateRemove, TemplateAction::Remove);
            // Bind each command to the saved style, even with no active drawing tool.
            for index in indices {
                let named = &saved.entries()[index];
                let title = lumora_core::i18n::trf(Msg::TemplateDuplicate, &[&named.name]);
                personal.push((title, false, ToolbarAction::EditTemplate(TemplateAction::Duplicate(index))));
                let msg = if saved.is_pinned(index) { Msg::TemplateUnpin } else { Msg::TemplatePin };
                let title = lumora_core::i18n::trf(msg, &[&named.name]);
                personal.push((title, false, ToolbarAction::EditTemplate(TemplateAction::TogglePinned(index))));
            }
        }
        personal.push((tr(Msg::TemplateExport).to_owned(), false, ToolbarAction::ExportTemplates));
        personal.push((tr(Msg::TemplateImport).to_owned(), false, ToolbarAction::ImportTemplates));
        out.push((Msg::TemplatePersonal, personal));
    }
    out
}

/// Opacity steps offered when the slider is in the "…" menu.
const OPACITY_PRESETS: [u8; 4] = [100, 75, 50, 25];

/// "Opacity: 60%".
fn opacity_tip(percent: u8) -> String {
    lumora_core::i18n::trf(Msg::OpacityTip, &[&percent])
}

/// The contextual checkbox for `tool`: its title and state.
fn toggle_option(tool: Tool, options: ToolOptions) -> Option<(Msg, bool)> {
    match tool {
        Tool::Arrow => Some((Msg::OptionCurved, options.curved_arrow)),
        Tool::Rect => Some((Msg::OptionRounded, options.rounded_rect)),
        Tool::Text => Some((Msg::OptionBackground, options.text_background)),
        _ => None,
    }
}

impl Toolbar {
    /// Show the active tool's options (unless they are in the "…" menu).
    fn sync_options(&self, tool: Tool, options: ToolOptions) {
        let toggle = toggle_option(tool, options);
        if let Some((m, on)) = toggle {
            self.toggle.setTitle(&NSString::from_str(tr(m)));
            self.toggle.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
        }
        self.redact.setSelectedSegment(isize::from(options.redact == RedactMode::Blur));
        let shown = self.slot_visible(SlotKind::Options);
        let crop = tool == Tool::Crop;
        fade(&self.toggle, shown && toggle.is_some());
        fade(&self.redact, shown && tool == Tool::Redact);
        fade(&self.apply_crop, shown && crop);
        fade(&self.reset_crop, shown && crop);
    }
}

/// Fade a contextual control in, or hide it at once (hidden controls must
/// not take clicks while fading).
fn fade(view: &NSView, visible: bool) {
    if !visible {
        view.setHidden(true);
        view.setAlphaValue(0.0);
        return;
    }
    if !view.isHidden() && view.alphaValue() >= 1.0 {
        return;
    }
    view.setAlphaValue(0.0);
    view.setHidden(false);
    NSAnimationContext::beginGrouping();
    NSAnimationContext::currentContext().setDuration(motion::HOVER_FADE);
    view.animator().setAlphaValue(1.0);
    NSAnimationContext::endGrouping();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_template_menu_shows_font_size_and_opacity_without_formatting_the_name() {
        use lumora_core::{annotate::Editor, Size};

        let mut editor = Editor::new(Size::new(400.0, 240.0));
        editor.set_tool(Tool::Text);
        editor.set_width(StrokeWidth::Thick);
        editor.set_opacity(65);
        let template = editor.annotation_template().unwrap();
        let mut saved = TemplateLibrary::default();
        assert!(saved.add("标题 {0}", template));
        let sections = style_sections(Tool::Select, Style::default(), None, &saved);
        let (_, items) = sections.iter().find(|(msg, _)| *msg == Msg::TemplatePersonal).unwrap();
        let details = lumora_core::i18n::trf(Msg::TemplateSizeOpacity, &[&34, &65]);
        assert_eq!(items[0].0, format!("标题 {{0}} · {} · {details} · {}", tr(Msg::ToolText), template.color().hex()));
        assert_eq!(items[0].2, ToolbarAction::UsePersonalTemplate { index: 0, template });
    }

    #[test]
    fn stale_menu_action_cannot_apply_a_replacement_or_a_shifted_identical_style() {
        let mut saved = TemplateLibrary::default();
        let style = AnnotationTemplate::red_arrow();
        assert!(saved.add("Review", style));
        assert!(saved.add("Other", style));
        let first = template_slot_guard(&saved, 0);
        let second = template_slot_guard(&saved, 1);
        saved.set_sort_order(TemplateSort::MostUsed);
        assert!(saved.mark_used_at(1, 42));
        assert_eq!(saved.menu_indices(), [1, 0]);
        assert!(first(&saved) && second(&saved));
        let mut replaced = saved.clone();
        assert!(replaced.replace(0, AnnotationTemplate::blue_box()));
        assert!(!first(&replaced));
        assert!(saved.remove(0));
        assert!(!first(&saved));
        assert!(!second(&saved));
    }

    #[test]
    fn tool_headers_and_source_bound_rows_follow_combined_filters() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        let rect = AnnotationTemplate::blue_box();
        assert!(saved.add("QA Box", rect));
        assert!(saved.add("Other", arrow));
        assert!(saved.add("QA Marker", AnnotationTemplate::yellow_highlighter()));
        assert!(saved.add("QA Arrow", arrow));
        assert!(saved.add("Draft", rect));
        assert!(saved.toggle_pinned(0));
        assert!(saved.toggle_pinned(1));
        assert!(saved.mark_used_at(0, 20));

        for (order, _) in TEMPLATE_SORTS {
            saved.set_sort_order(order);
            let (_, rows) = style_sections(Tool::Select, Style::default(), None, &saved)
                .into_iter()
                .find(|(title, _)| *title == Msg::TemplatePersonal)
                .unwrap();
            let check = |query, tool, only, headers: &[Tool], slots: &[usize]| {
                let (groups, count, _) = template_results(&saved, query, tool, only, TemplateUsageFilter::default());
                let visible: Vec<_> = saved
                    .menu_tools()
                    .into_iter()
                    .filter(|&kind| groups.indices_for_tool(&saved, kind).next().is_some())
                    .collect();
                assert_eq!(visible, headers);
                assert_eq!(groups.indices_by_tool(&saved).collect::<Vec<_>>(), slots);
                let count_label = lumora_core::i18n::trf(Msg::TemplateResultCount, &[&slots.len(), &5]);
                assert_eq!(count, (!query.trim().is_empty() || tool.is_some() || only).then_some(count_label));
                let mut applied = Vec::new();
                let mut copied = Vec::new();
                let mut toggled = Vec::new();
                for (title, _, action) in &rows {
                    if !template_action_visible(*action, &groups, &saved) {
                        continue;
                    }
                    match *action {
                        ToolbarAction::UsePersonalTemplate { index, template } => {
                            assert_eq!(template, saved.entries()[index].template);
                            assert_eq!(title.contains(tr(Msg::TemplatePinned)), saved.is_pinned(index));
                            applied.push(index);
                        }
                        ToolbarAction::EditTemplate(TemplateAction::Duplicate(i)) => copied.push(i),
                        ToolbarAction::EditTemplate(TemplateAction::TogglePinned(i)) => toggled.push(i),
                        _ => {}
                    }
                }
                assert_eq!(applied, slots);
                assert_eq!(copied, slots);
                assert_eq!(toggled, slots);
            };
            let tools = [Tool::Arrow, Tool::Rect, Tool::Highlighter];
            check("", None, false, &tools, &[1, 3, 0, 4, 2]);
            // The first arrow is hidden, but its heading must remain above the second.
            check(" qA ", None, false, &tools, &[3, 0, 2]);
            check("qa", None, true, &[Tool::Rect], &[0]);
            check("qa", Some(Tool::Arrow), true, &[], &[]);
            check("qa", Some(Tool::Arrow), false, &[Tool::Arrow], &[3]);
            check("", None, true, &[Tool::Arrow, Tool::Rect], &[1, 0]);
            check("missing", None, false, &[], &[]);
            check(" 　", None, false, &tools, &[1, 3, 0, 4, 2]);
        }
    }

    #[test]
    fn template_headers_share_the_localized_tool_filter_labels() {
        use lumora_core::i18n::Language;

        for (tool, labels) in [
            (Tool::Arrow, ["Arrow (A)", "箭头（A）", "箭頭（A）"]),
            (Tool::Rect, ["Rectangle (R)", "矩形（R）", "矩形（R）"]),
            (Tool::Ellipse, ["Ellipse (O)", "椭圆（O）", "橢圓（O）"]),
            (Tool::Line, ["Line (L)", "直线（L）", "直線（L）"]),
            (Tool::Pen, ["Pen (P)", "画笔（P）", "畫筆（P）"]),
            (Tool::Highlighter, ["Highlighter (H)", "荧光笔（H）", "熒光筆（H）"]),
            (Tool::Text, ["Text (T)", "文字（T）", "文字（T）"]),
            (Tool::Step, ["Numbered Step (N)", "序号（N）", "序號（N）"]),
        ] {
            assert_eq!(Language::ALL.map(|lang| tool_tip(tool).text(lang)), labels);
        }
        assert_eq!(Language::ALL.map(|lang| Msg::TemplatePinned.text(lang)), ["Pinned", "已置顶", "已置頂"]);
    }

    #[test]
    fn tool_filtered_rows_keep_their_check_count_and_source_bound_commands() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        let rect = AnnotationTemplate::blue_box();
        assert!(saved.add("QA box", rect));
        assert!(saved.add("Other", arrow));
        assert!(saved.add("QA arrow", arrow));
        assert!(saved.toggle_pinned(0));
        assert!(saved.mark_used_at(2, 1));
        let edit = ToolbarAction::EditTemplate;
        for (order, _) in TEMPLATE_SORTS {
            saved.set_sort_order(order);
            let groups = saved.menu_groups_for_tool("qa", Some(Tool::Arrow));
            let (_, rows) = style_sections(Tool::Select, Style::default(), Some(arrow), &saved)
                .into_iter()
                .find(|(title, _)| *title == Msg::TemplatePersonal)
                .unwrap();
            let visible: Vec<_> = rows.iter().filter(|row| template_action_visible(row.2, &groups, &saved)).collect();
            assert!(visible[0].0.ends_with(&lumora_core::i18n::trf(Msg::TemplateUseCount, &[&1])));
            assert!(visible[0].1);
            assert_eq!(
                template_rename_title(&groups, &saved),
                lumora_core::i18n::trf(Msg::TemplateRenameNamed, &[&"QA arrow"])
            );
            assert_eq!(
                visible.iter().map(|row| row.2).collect::<Vec<_>>(),
                [
                    ToolbarAction::UsePersonalTemplate { index: 2, template: arrow },
                    edit(TemplateAction::Save(arrow)),
                    edit(TemplateAction::SetDefault),
                    edit(TemplateAction::Rename),
                    edit(TemplateAction::Remove),
                    edit(TemplateAction::Duplicate(2)),
                    edit(TemplateAction::TogglePinned(2)),
                    ToolbarAction::ExportTemplates,
                    ToolbarAction::ImportTemplates,
                ]
            );
        }
    }

    #[test]
    fn sorted_filtered_commands_keep_source_slots_and_expire_with_the_menu() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(saved.add("QA box", AnnotationTemplate::blue_box()));
        assert!(saved.add("Z QA", arrow));
        assert!(saved.add("A QA", arrow));
        assert!(saved.add("Other", arrow));
        saved.set_sort_order(TemplateSort::Name);
        let session = TemplateMenuSession::default();
        session.query.replace("qa".into());
        session.tool.set(Some(Tool::Arrow));
        let groups = session.groups(&saved);
        assert_eq!(groups.unpinned, [2, 1]);
        let (_, rows) = style_sections(Tool::Select, Style::default(), None, &saved)
            .into_iter()
            .find(|(title, _)| *title == Msg::TemplatePersonal)
            .unwrap();
        let first = rows.into_iter().find(|row| template_action_visible(row.2, &groups, &saved)).unwrap().2;
        assert_eq!(first, ToolbarAction::UsePersonalTemplate { index: 2, template: arrow });

        let live = Rc::new(RefCell::new(saved.clone()));
        let calls = Rc::new(RefCell::new(Vec::new()));
        let log = calls.clone();
        let on: ToolbarHandler = Rc::new(move |action| log.borrow_mut().push(action));
        let apply = session.action_handler(live.clone(), first, on.clone(), || unreachable!());
        let sort = ToolbarAction::SortTemplates(TemplateSort::Original);
        let change_order = session.action_handler(live.clone(), sort, on, || unreachable!());
        session.track(|| {
            change_order();
            live.borrow_mut().set_sort_order(TemplateSort::Original);
            session.refresh(&saved, &live.borrow());
            assert_eq!(session.groups(&live.borrow()).unpinned, [1, 2]);
            apply();
        });
        // Restore the exact snapshot so only the expired menu lifetime blocks these calls.
        live.borrow_mut().set_sort_order(saved.sort_order());
        apply();
        change_order();
        assert_eq!(*calls.borrow(), [sort, first]);
    }

    #[test]
    fn result_count_includes_both_groups_and_only_personal_templates() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(saved.add("QA one", arrow));
        assert!(saved.add("QA two", arrow));
        assert!(saved.add("QA box", AnnotationTemplate::blue_box()));
        assert!(saved.add("Draft", arrow));
        assert!(saved.toggle_pinned(0));
        assert!(saved.mark_used_at(1, 42));
        for (sort, _) in TEMPLATE_SORTS {
            saved.set_sort_order(sort);
            for (query, tool, expected) in [
                ("", None, None),
                (" \t ", None, None),
                ("a", None, Some(4)),
                (" QA ", None, Some(3)),
                (" \t ", Some(Tool::Arrow), Some(3)),
                (" qA ", Some(Tool::Arrow), Some(2)),
                ("box", Some(Tool::Arrow), Some(0)),
                ("missing", None, Some(0)),
            ] {
                let (_, title, _) = template_results(&saved, query, tool, false, TemplateUsageFilter::default());
                let expected = expected.map(|n| lumora_core::i18n::trf(Msg::TemplateResultCount, &[&n, &4]));
                assert_eq!(title, expected, "{sort:?}, {query:?}, {tool:?}");
            }
        }
    }

    #[test]
    fn pinned_only_intersects_name_and_tool_without_resorting_or_renumbering() {
        let arrow = AnnotationTemplate::red_arrow();
        let mut saved = TemplateLibrary::default();
        for (name, style, uses, time) in [
            ("Review Z", arrow, 2, 10),
            ("Review A", arrow, 4, 40),
            ("Review Box", AnnotationTemplate::blue_box(), 1, 50),
            ("review B", arrow, 1, 20),
            ("Review C", arrow, 3, 30),
            ("Other", arrow, 1, 60),
        ] {
            assert!(saved.add(name, style));
            let index = saved.entries().len() - 1;
            if index != 1 {
                assert!(saved.toggle_pinned(index));
            }
            for _ in 0..uses {
                assert!(saved.mark_used_at(index, time));
            }
        }

        for (sort, expected) in [
            (TemplateSort::Original, [0, 3, 4]),
            (TemplateSort::Name, [3, 4, 0]),
            (TemplateSort::Recent, [4, 3, 0]),
            (TemplateSort::MostUsed, [4, 0, 3]),
        ] {
            saved.set_sort_order(sort);
            let before = saved.clone();
            let session = TemplateMenuSession::default();
            let update = session.filter_handler(|_, _, _, _| {});
            update(TemplateFilterChange::PinnedOnly(true));
            update(TemplateFilterChange::Search("  ReViEW ".into()));
            update(TemplateFilterChange::SelectTool(Some(Tool::Arrow)));
            let groups = session.groups(&saved);
            assert_eq!(groups.pinned, expected);
            assert!(groups.unpinned.is_empty());
            let (rows, count, _) =
                template_results(&saved, "  ReViEW ", Some(Tool::Arrow), true, TemplateUsageFilter::default());
            assert_eq!(groups, rows);
            assert_eq!(count, Some(lumora_core::i18n::trf(Msg::TemplateResultCount, &[&3, &6])));
            for index in 0..saved.entries().len() {
                let template = saved.entries()[index].template;
                for action in [
                    ToolbarAction::UsePersonalTemplate { index, template },
                    ToolbarAction::EditTemplate(TemplateAction::Duplicate(index)),
                    ToolbarAction::EditTemplate(TemplateAction::TogglePinned(index)),
                ] {
                    assert_eq!(template_action_visible(action, &groups, &saved), expected.contains(&index));
                    assert_eq!(session.action_guard(&saved, action)(&saved), expected.contains(&index));
                }
            }
            update(TemplateFilterChange::PinnedOnly(false));
            assert_eq!(session.groups(&saved), saved.menu_groups_for_tool("review", Some(Tool::Arrow)));
            assert_eq!(saved, before);
        }
    }

    fn usage_at_day(day: u64, range: TemplateUsageRange) -> TemplateUsageFilter {
        let now = std::time::UNIX_EPOCH + std::time::Duration::from_secs(day * 86_400 + 3600);
        TemplateUsageFilter::new(range, now, |t| lumora_core::history::HistoryDay {
            start: t - t % 86_400,
            weekday: 1,
            day_of_month: 1,
        })
    }

    #[test]
    fn usage_counts_follow_filters_and_commands_keep_source_slots_in_every_sort() {
        use TemplateFilterChange::{Clear, PinnedOnly, Search, SelectTool, Usage};
        use TemplateUsageRange::{All, Earlier, Last7Days, Today};
        use ToolbarAction::{EditTemplate, UsePersonalTemplate};

        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        for (i, (name, style, day)) in [
            ("QA Old", arrow, 3),
            ("QA Box", AnnotationTemplate::blue_box(), 10),
            ("Other", arrow, 10),
            ("QA Week", arrow, 4),
            ("QA Today", arrow, 10),
            ("QA New", arrow, 0),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(saved.add(name, style));
            if day != 0 {
                assert!(saved.mark_used_at(i, day * 86_400_000));
            }
            if i != 3 {
                assert!(saved.toggle_pinned(i));
            }
        }
        assert!(saved.set_default_index(Some(0)));
        for (sort, _) in TEMPLATE_SORTS {
            saved.set_sort_order(sort);
            let session = TemplateMenuSession::default();
            session.usage.set(usage_at_day(10, All));
            let library = saved.clone();
            let displayed = Rc::new(RefCell::new(None));
            let out = displayed.clone();
            let update = session.filter_handler(move |text, tool, only, usage| {
                out.replace(Some(template_results(&library, text, tool, only, usage)));
            });
            let check = |counts, slots: &[usize]| {
                let view = displayed.borrow();
                let (groups, count, totals) = view.as_ref().unwrap();
                assert_eq!(*totals, counts);
                assert_eq!(groups, &session.groups(&saved));
                assert_eq!(groups.indices().collect::<Vec<_>>(), slots);
                assert_eq!(*count, Some(lumora_core::i18n::trf(Msg::TemplateResultCount, &[&slots.len(), &6])));
            };
            let apply = session.action_guard(&saved, UsePersonalTemplate { index: 4, template: arrow });
            let remove = session.action_guard(&saved, EditTemplate(TemplateAction::Remove));
            let set = session.action_guard(&saved, EditTemplate(TemplateAction::SetDefault));
            let clear = session.action_guard(&saved, EditTemplate(TemplateAction::ClearDefault));
            update(Search("  qA  ".into()));
            update(SelectTool(Some(Tool::Arrow)));
            update(Usage(Last7Days));
            check([4, 1, 2, 1], &[4, 3]);
            update(PinnedOnly(true));
            update(Usage(Today));
            check([3, 1, 1, 1], &[4]);
            assert!(apply(&saved) && remove(&saved) && set(&saved) && !clear(&saved));
            update(Usage(Earlier));
            check([3, 1, 1, 1], &[0]);
            assert!(!apply(&saved) && remove(&saved) && !set(&saved) && clear(&saved));
            update(Search("NEW".into()));
            check([1, 0, 0, 0], &[]);
            assert!(!apply(&saved) && !remove(&saved) && !set(&saved) && !clear(&saved));
            update(Usage(All));
            check([1, 0, 0, 0], &[5]);
            update(Usage(Today));
            update(Search(String::new()));
            assert_eq!(session.groups(&saved).indices().count(), 2);
            assert_eq!(session.usage.get().range, Today);
            update(Clear);
            assert_eq!(session.groups(&saved), saved.menu_groups(""));
            assert_eq!(session.usage.get().range, All);
            assert_eq!(displayed.borrow().as_ref().unwrap().1, None);
            update(Usage(Earlier));
            check([6, 3, 4, 1], &[0]);
            update(Clear);
            assert_eq!(session.groups(&saved), saved.menu_groups(""));
        }
    }

    #[test]
    fn time_range_hint_only_appears_when_all_times_would_restore_matches() {
        let today = usage_at_day(10, TemplateUsageRange::Today);
        let hint = |saved: &TemplateLibrary, query, tool, pinned| {
            let (rows, count, totals) = template_results(saved, query, tool, pinned, today);
            assert!(rows.is_empty());
            assert_eq!(count, Some(lumora_core::i18n::trf(Msg::TemplateResultCount, &[&0, &saved.entries().len()])));
            template_empty_message(saved, tool, pinned, totals[0])
        };
        let mut saved = TemplateLibrary::default();
        assert_eq!(hint(&saved, "", None, false), Msg::TemplateEmpty);
        assert!(saved.add("Draft", AnnotationTemplate::red_arrow()));
        assert_eq!(hint(&saved, "other", None, false), Msg::TemplateNoMatches);
        assert_eq!(hint(&saved, "", Some(Tool::Rect), false), Msg::TemplateNoToolMatches);
        assert_eq!(hint(&saved, "", None, true), Msg::TemplateNoPinnedMatches);
        assert!(saved.toggle_pinned(0));
        assert_eq!(hint(&saved, "  dRaFt  ", Some(Tool::Arrow), true), Msg::TemplateNoUsageMatches);
    }

    #[test]
    fn usage_selection_survives_reopen_but_refreshes_local_dates_and_rejects_late_changes() {
        use TemplateUsageRange::{All, Earlier, Today};
        let mut saved = TemplateLibrary::default();
        assert!(saved.add("A", AnnotationTemplate::red_arrow()));
        assert!(saved.mark_used_at(0, 10 * 86_400_000));
        let session = TemplateMenuSession::default();
        let other = TemplateMenuSession::default();
        session.usage.set(usage_at_day(10, All));
        let update = session.filter_handler(|_, _, _, _| {});
        update(TemplateFilterChange::Usage(Today));
        assert_eq!(session.groups(&saved).only_index(), Some(0));
        session.track(|| {});
        session.usage.set(usage_at_day(11, session.usage.get().range));
        update(TemplateFilterChange::Usage(Earlier));
        assert_eq!(session.usage.get().range, Today);
        assert!(session.groups(&saved).is_empty());
        assert_eq!(other.usage.get().range, All);
        assert_eq!(other.groups(&saved).only_index(), Some(0));
    }

    #[test]
    fn usage_changes_in_another_window_cannot_redirect_an_edit_before_or_after_filtering() {
        use TemplateUsageRange::{All, Today};
        let mut saved = TemplateLibrary::default();
        for (name, day) in [("A", 10), ("B", 3)] {
            assert!(saved.add(name, AnnotationTemplate::red_arrow()));
            assert!(saved.mark_used_at(saved.entries().len() - 1, day * 86_400_000));
        }
        let mut changed = saved.clone();
        assert!(changed.mark_used_at(0, 3 * 86_400_000));
        assert!(changed.mark_used_at(1, 10 * 86_400_000));
        for initial in [All, Today] {
            let session = TemplateMenuSession::default();
            session.usage.set(usage_at_day(10, initial));
            let update = session.filter_handler(|_, _, _, _| {});
            let remove = session.action_guard(&saved, ToolbarAction::EditTemplate(TemplateAction::Remove));
            let export = session.action_guard(&saved, ToolbarAction::ExportTemplates);
            let mut same = saved.clone();
            assert!(same.mark_used_at(0, 10 * 86_400_000 + 1));
            session.refresh(&saved, &same);
            assert!(remove(&same));
            session.refresh(&same, &changed);
            if initial == All {
                assert!(remove(&changed));
                update(TemplateFilterChange::Usage(Today));
            }
            assert_eq!(session.groups(&saved).only_index(), Some(0));
            assert_eq!(session.groups(&changed).only_index(), Some(1));
            assert!(!remove(&changed));
            assert!(export(&changed));
        }
    }

    #[test]
    fn pinned_only_with_no_pins_shows_zero_and_can_be_cleared() {
        use TemplateFilterChange::{Clear, PinnedOnly};

        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(saved.add("Draft", arrow));
        let session = TemplateMenuSession::default();
        let library = saved.clone();
        let update = session.filter_handler(move |query, tool, only, usage| {
            let (groups, count, _) = template_results(&library, query, tool, only, usage);
            assert_eq!(groups.is_empty(), only);
            assert_eq!(count, only.then(|| lumora_core::i18n::trf(Msg::TemplateResultCount, &[&0, &1])));
        });
        update(PinnedOnly(true));
        for action in [
            ToolbarAction::EditTemplate(TemplateAction::Rename),
            ToolbarAction::EditTemplate(TemplateAction::Remove),
            ToolbarAction::EditTemplate(TemplateAction::Replace(AnnotationTemplate::blue_box())),
        ] {
            assert!(!session.action_guard(&saved, action)(&saved));
        }
        assert!(session.action_guard(&saved, ToolbarAction::ExportTemplates)(&saved));
        assert!(session.action_guard(&saved, ToolbarAction::ImportTemplates)(&saved));
        update(Clear);
        assert_eq!(session.groups(&saved).only_index(), Some(0));
    }

    #[test]
    fn pinned_only_reopens_with_new_pins_without_retargeting_old_commands() {
        use TemplateFilterChange::{PinnedOnly, Search, SelectTool};

        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(saved.add("审阅 A", arrow));
        assert!(saved.add("审阅 B", arrow));
        assert!(saved.toggle_pinned(1));
        let session = TemplateMenuSession::default();
        let other = TemplateMenuSession::default();
        let update = session.filter_handler(|_, _, _, _| {});
        update(Search("审阅".into()));
        update(SelectTool(Some(Tool::Arrow)));
        update(PinnedOnly(true));
        let rename = session.action_guard(&saved, ToolbarAction::EditTemplate(TemplateAction::Rename));
        assert!(rename(&saved));
        assert_eq!(session.groups(&saved).only_index(), Some(1));
        assert_eq!(other.groups(&saved).indices().collect::<Vec<_>>(), [1, 0]);

        let mut changed = saved.clone();
        assert!(changed.toggle_pinned(1));
        assert!(changed.toggle_pinned(0));
        session.refresh(&saved, &changed);
        assert!(!rename(&changed));
        update(PinnedOnly(false));
        assert_eq!(session.groups(&changed).only_index(), Some(0));
        let _fresh = session.filter_handler(|query, tool, only, _| {
            assert_eq!(query, "审阅");
            assert_eq!(tool, Some(Tool::Arrow));
            assert!(only);
        });
        assert!(session.action_guard(&changed, ToolbarAction::EditTemplate(TemplateAction::Rename))(&changed));
        assert!(!other.pinned_only.get());
    }

    #[test]
    fn enabling_pinned_only_after_a_pin_swap_cannot_redirect_a_menu_command() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(saved.add("A", arrow));
        assert!(saved.add("B", arrow));
        assert!(saved.toggle_pinned(0));
        let session = TemplateMenuSession::default();
        let update = session.filter_handler(|_, _, _, _| {});
        let rename = session.action_guard(&saved, ToolbarAction::EditTemplate(TemplateAction::Rename));
        let mut changed = saved.clone();
        assert!(changed.toggle_pinned(0));
        assert!(changed.toggle_pinned(1));
        session.refresh(&saved, &changed);
        assert!(rename(&changed)); // Both slots are still visible.
        update(TemplateFilterChange::PinnedOnly(true));
        assert_eq!(session.groups(&saved).only_index(), Some(0));
        assert_eq!(session.groups(&changed).only_index(), Some(1));
        assert!(!rename(&changed));

        let fresh = session.action_guard(&changed, ToolbarAction::EditTemplate(TemplateAction::Rename));
        let mut sorted = changed.clone();
        assert!(sorted.mark_used_at(0, 7));
        sorted.set_sort_order(TemplateSort::Recent);
        session.refresh(&changed, &sorted);
        assert!(fresh(&sorted));
    }

    #[test]
    fn pin_changes_keep_library_commands_live_but_reject_stale_row_targets() {
        use ToolbarAction::{EditTemplate, ExportTemplates, ImportTemplates, SortTemplates};

        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(saved.add("A", arrow));
        assert!(saved.add("B", arrow));
        assert!(saved.toggle_pinned(0));
        let mut changed = saved.clone();
        assert!(changed.toggle_pinned(0));
        assert!(changed.toggle_pinned(1));

        for enable_first in [true, false] {
            let session = TemplateMenuSession::default();
            let update = session.filter_handler(|_, _, _, _| {});
            if enable_first {
                update(TemplateFilterChange::PinnedOnly(true));
            }
            let sort = session.action_guard(&saved, SortTemplates(TemplateSort::MostUsed));
            let export = session.action_guard(&saved, ExportTemplates);
            let save = session.action_guard(&saved, EditTemplate(TemplateAction::Save(arrow)));
            let import = session.action_guard(&saved, ImportTemplates);
            let rename = session.action_guard(&saved, EditTemplate(TemplateAction::Rename));
            session.refresh(&saved, &changed);
            if !enable_first {
                update(TemplateFilterChange::PinnedOnly(true));
            }
            assert!(session.pinned_only.get());
            assert!(sort(&changed) && export(&changed) && save(&changed));
            assert!(!import(&changed) && !rename(&changed));
            let mut sorted = changed.clone();
            sorted.set_sort_order(TemplateSort::Recent);
            assert!(!sort(&sorted));
            session.track(|| {});
            assert!(!sort(&changed) && !export(&changed) && !save(&changed));
        }
    }

    #[test]
    fn clear_filters_restores_both_groups_and_commands_in_one_update() {
        use TemplateFilterChange::{Clear, PinnedOnly, Search, SelectTool};

        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(saved.add("Review", arrow));
        assert!(saved.add("Box", AnnotationTemplate::blue_box()));
        assert!(saved.add("Draft", arrow));
        assert!(saved.toggle_pinned(1));
        assert!(saved.mark_used_at(2, 7));
        for (sort, _) in TEMPLATE_SORTS {
            saved.set_sort_order(sort);
            let session = TemplateMenuSession::default();
            let apply = session.action_guard(&saved, ToolbarAction::UsePersonalTemplate { index: 0, template: arrow });
            let renders = Rc::new(RefCell::new(Vec::new()));
            let log = renders.clone();
            let library = saved.clone();
            let update = session.filter_handler(move |text, tool, only, usage| {
                let (groups, count, _) = template_results(&library, text, tool, only, usage);
                log.borrow_mut().push((groups, count));
            });
            let all = (saved.menu_groups(""), None);
            assert_eq!(renders.borrow()[0], all);
            update(Search(" \t ".into()));
            update(Clear);
            assert_eq!(renders.borrow().len(), 2);
            assert_eq!(&*session.query.borrow(), " \t ");
            for (text, tool, only) in [
                ("Box", None, false),
                ("", Some(Tool::Rect), false),
                (" \t ", Some(Tool::Rect), false),
                ("Box", Some(Tool::Arrow), false),
                ("Draft", Some(Tool::Arrow), false),
                ("", None, true),
                ("Box", Some(Tool::Rect), true),
                ("Draft", Some(Tool::Arrow), true),
            ] {
                update(Search(text.into()));
                update(SelectTool(tool));
                update(PinnedOnly(only));
                assert!(renders.borrow().last().unwrap().1.is_some());
                assert!(!apply(&saved));
                let before = renders.borrow().len();
                update(Clear);
                assert_eq!(renders.borrow().len(), before + 1);
                assert_eq!(renders.borrow().last(), Some(&all));
                assert!(session.query.borrow().is_empty());
                assert_eq!(session.tool.get(), None);
                assert!(!session.pinned_only.get());
                assert!(apply(&saved));
                update(Clear);
                assert_eq!(renders.borrow().len(), before + 1);
            }
        }
    }

    #[test]
    fn clear_filters_is_window_local_and_expired_controls_cannot_restore_or_clear_filters() {
        use TemplateFilterChange::{Clear, Search, SelectTool};

        let first = TemplateMenuSession::default();
        let second = TemplateMenuSession::default();
        let stale = first.filter_handler(|_, _, _, _| {});
        let other = second.filter_handler(|_, _, _, _| {});
        first.track(|| {
            stale(Search("Box".into()));
            stale(SelectTool(Some(Tool::Arrow)));
            other(Search("Draft".into()));
            other(SelectTool(Some(Tool::Rect)));
        });
        stale(Clear);
        assert_eq!(&*first.query.borrow(), "Box");
        assert_eq!(first.tool.get(), Some(Tool::Arrow));
        let current = first.filter_handler(|_, _, _, _| {});
        current(Clear);
        stale(Search("Box".into()));
        stale(SelectTool(Some(Tool::Arrow)));
        assert!(first.query.borrow().is_empty());
        assert_eq!(first.tool.get(), None);
        assert_eq!(&*second.query.borrow(), "Draft");
        assert_eq!(second.tool.get(), Some(Tool::Rect));
        current(Search("Review".into()));
        stale(Clear);
        other(Clear);
        assert_eq!(&*first.query.borrow(), "Review");
        assert!(second.query.borrow().is_empty());
        assert_eq!(second.tool.get(), None);
    }

    #[test]
    fn result_count_tracks_reopening_and_clearing_filters_per_window() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(saved.add("Review", arrow));
        assert!(saved.add("Draft", arrow));
        assert!(saved.add("Box", AnnotationTemplate::blue_box()));
        let first = TemplateMenuSession::default();
        let second = TemplateMenuSession::default();
        let count = |session: &TemplateMenuSession| {
            template_results(
                &saved,
                &session.query.borrow(),
                session.tool.get(),
                session.pinned_only.get(),
                session.usage.get(),
            )
            .1
        };
        let of_three = |n| Some(lumora_core::i18n::trf(Msg::TemplateResultCount, &[&n, &3]));
        first.query.replace("Review".into());
        first.tool.set(Some(Tool::Arrow));
        second.query.replace("Box".into());
        second.tool.set(Some(Tool::Arrow));
        first.track(|| assert_eq!(count(&first), of_three(1)));
        assert_eq!(count(&second), of_three(0));
        assert_eq!(count(&first), of_three(1));
        first.query.borrow_mut().clear();
        assert_eq!(count(&first), of_three(2));
        assert_eq!(count(&second), of_three(0));
        second.tool.set(None);
        assert_eq!(count(&second), of_three(1));
        first.tool.set(None);
        assert_eq!(count(&first), None);
        assert_eq!(count(&second), of_three(1));

        let mut updated = saved.clone();
        assert!(updated.remove(2));
        second.refresh(&saved, &updated);
        let (_, title, _) = template_results(
            &updated,
            &second.query.borrow(),
            second.tool.get(),
            second.pinned_only.get(),
            second.usage.get(),
        );
        assert_eq!(title, Some(lumora_core::i18n::trf(Msg::TemplateResultCount, &[&0, &2])));
    }

    #[test]
    fn filters_are_local_to_a_window_and_fall_back_only_when_a_tool_disappears() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        let rect = AnnotationTemplate::blue_box();
        assert!(saved.add("QA box", rect));
        assert!(saved.add("QA arrow", arrow));
        assert!(saved.add("Other", arrow));
        let first = TemplateMenuSession::default();
        let second = TemplateMenuSession::default();
        first.query.replace(" QA ".into());
        first.tool.set(Some(Tool::Arrow));
        second.tool.set(Some(Tool::Rect));
        first.invalidate(); // Reopen the menu in the same window.
        assert_eq!(first.groups(&saved).only_index(), Some(1));
        assert_eq!(second.groups(&saved).only_index(), Some(0));

        let mut updated = saved.clone();
        assert!(updated.replace(1, rect));
        first.refresh(&saved, &updated);
        assert_eq!(first.tool.get(), Some(Tool::Arrow));
        assert!(first.groups(&updated).is_empty());
        let stale = first.guard();
        assert!(updated.remove(2));
        first.refresh(&saved, &updated);
        second.refresh(&saved, &updated);
        assert!(!stale());
        assert_eq!(first.tool.get(), None);
        assert_eq!(&*first.query.borrow(), " QA ");
        assert_eq!(first.groups(&updated).unpinned, [0, 1]);
        assert_eq!(second.tool.get(), Some(Tool::Rect));
        assert!(second.query.borrow().is_empty());
        assert_eq!(TemplateMenuSession::default().groups(&saved), saved.menu_groups(""));
    }

    #[test]
    fn dismissed_menu_rejects_late_commands_before_the_next_open() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(saved.add("QA B", arrow));
        assert!(saved.add("QA A", arrow));
        let session = TemplateMenuSession::default();
        session.tool.set(Some(Tool::Arrow));
        session.query.replace("qa".into());
        let control = session.guard();
        let apply = session.action_guard(&saved, ToolbarAction::UsePersonalTemplate { index: 0, template: arrow });
        let mut updated = saved.clone();
        updated.set_sort_order(TemplateSort::MostUsed);
        assert!(updated.mark_used_at(1, 42));
        assert!(updated.toggle_pinned(1));
        session.track(|| {
            session.refresh(&saved, &updated);
            assert_eq!(session.groups(&updated).indices().collect::<Vec<_>>(), [1, 0]);
            assert!(control() && apply(&updated));
        });
        assert!(!control());
        assert!(!apply(&updated));
        assert_eq!(session.tool.get(), Some(Tool::Arrow));
        assert_eq!(&*session.query.borrow(), "qa");
    }

    #[test]
    fn reopening_one_menu_expires_its_callbacks_only() {
        let first = TemplateMenuSession::default();
        let other = TemplateMenuSession::default();
        let old_control = first.guard();
        let old_row = first.guard();
        let other_row = other.guard();
        assert!(old_control() && old_row() && other_row());
        first.invalidate();
        let new_row = first.guard();
        assert!(!old_control() && !old_row());
        assert!(new_row() && other_row());
        drop(first);
        assert!(!new_row() && other_row());
    }

    #[test]
    fn duplicate_from_filtered_menu_skips_hidden_case_conflicts_and_resets_usage() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(saved.add("i\u{307}RIS (2)", AnnotationTemplate::blue_box()));
        assert!(saved.add("İris", arrow));
        assert!(saved.toggle_pinned(1));
        assert!(saved.mark_used_at(1, 12));
        saved.set_sort_order(TemplateSort::MostUsed);
        let session = TemplateMenuSession::default();
        session.tool.set(Some(Tool::Arrow));
        let groups = session.groups(&saved);
        let (_, rows) = style_sections(Tool::Select, Style::default(), None, &saved)
            .into_iter()
            .find(|(msg, _)| *msg == Msg::TemplatePersonal)
            .unwrap();
        let copies: Vec<_> = rows
            .into_iter()
            .filter(|(_, _, action)| {
                matches!(action, ToolbarAction::EditTemplate(TemplateAction::Duplicate(_)))
                    && template_action_visible(*action, &groups, &saved)
            })
            .collect();
        let action = ToolbarAction::EditTemplate(TemplateAction::Duplicate(1));
        assert_eq!(copies, [(lumora_core::i18n::trf(Msg::TemplateDuplicate, &[&"İris"]), false, action)]);
        let saved = Rc::new(RefCell::new(saved));
        let target = saved.clone();
        let click = session.action_handler(
            saved.clone(),
            action,
            Rc::new(move |selected| {
                assert_eq!(selected, action);
                assert!(target.borrow_mut().duplicate(1));
            }),
            || panic!("current row rejected"),
        );
        click();
        let saved = saved.borrow();
        assert_eq!(saved.entries()[2].name, "İris (3)");
        assert_eq!(saved.entries()[2].template, arrow);
        assert_eq!((saved.use_count(1), saved.use_count(2)), (1, 0));
        assert_eq!(session.groups(&saved), TemplateMenuGroups { pinned: vec![1], unpinned: vec![2] });
    }

    #[test]
    fn stale_duplicate_reports_renamed_replaced_shifted_or_missing_target_without_dispatch() {
        let mut original = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(original.add("Draft", arrow));
        assert!(original.add("Next", arrow));
        let session = TemplateMenuSession::default();
        let saved = Rc::new(RefCell::new(original.clone()));
        let warnings = Rc::new(Cell::new(0));
        let count = warnings.clone();
        let click = session.action_handler(
            saved.clone(),
            ToolbarAction::EditTemplate(TemplateAction::Duplicate(0)),
            Rc::new(|_| panic!("stale action reached the editor")),
            move || count.set(count.get() + 1),
        );
        // Check slot identity independently of session invalidation on refresh.
        let mut renamed = original.clone();
        assert!(renamed.rename(0, "DRAFT"));
        let mut replaced = original.clone();
        assert!(replaced.replace(0, AnnotationTemplate::blue_box()));
        let mut shifted = original;
        assert!(shifted.remove(0));
        for changed in [renamed, replaced, shifted, TemplateLibrary::default()] {
            saved.replace(changed.clone());
            click();
            assert_eq!(*saved.borrow(), changed);
        }
        assert_eq!(warnings.get(), 4);
    }

    #[test]
    fn expired_duplicate_warns_only_in_its_window_and_leaves_the_other_menu_live() {
        let mut original = TemplateLibrary::default();
        assert!(original.add("Ink", AnnotationTemplate::red_arrow()));
        assert!(original.add("Box", AnnotationTemplate::blue_box()));
        let first = TemplateMenuSession::default();
        let second = TemplateMenuSession::default();
        first.query.replace("ink".into());
        second.tool.set(Some(Tool::Rect));
        let a = Rc::new(RefCell::new(original.clone()));
        let b = Rc::new(RefCell::new(original.clone()));
        let warned = Rc::new(Cell::new(false));
        let flag = warned.clone();
        let late = first.action_handler(
            a.clone(),
            ToolbarAction::EditTemplate(TemplateAction::Duplicate(0)),
            Rc::new(|_| panic!("dismissed menu dispatched")),
            move || flag.set(true),
        );
        let target = b.clone();
        let click = second.action_handler(
            b.clone(),
            ToolbarAction::EditTemplate(TemplateAction::Duplicate(1)),
            Rc::new(move |action| {
                let ToolbarAction::EditTemplate(TemplateAction::Duplicate(index)) = action else {
                    panic!("unexpected command");
                };
                assert!(target.borrow_mut().duplicate(index));
            }),
            || panic!("other window expired"),
        );
        first.track(|| {});
        late();
        assert!(warned.get());
        assert_eq!(*a.borrow(), original);
        assert_eq!(*b.borrow(), original);
        click();
        let updated = b.borrow();
        assert_eq!(updated.entries()[2].name, "Box (2)");
        first.refresh(&original, &updated);
        second.refresh(&original, &updated);
        assert_eq!(first.groups(&updated).only_index(), Some(0));
        assert_eq!(second.groups(&updated).unpinned, [1, 2]);
    }

    #[test]
    fn expired_or_changed_import_only_warns_its_own_window_and_never_dispatches() {
        let mut original = TemplateLibrary::default();
        assert!(original.add("Ink", AnnotationTemplate::red_arrow()));
        let saved = Rc::new(RefCell::new(original.clone()));
        let first = TemplateMenuSession::default();
        let other = TemplateMenuSession::default();
        first.query.replace("missing".into());
        other.tool.set(Some(Tool::Rect));
        let warnings = Rc::new(Cell::new(0));
        let calls = Rc::new(Cell::new(0));
        let clicks = calls.clone();
        let on: ToolbarHandler = Rc::new(move |action| {
            assert_eq!(action, ToolbarAction::ImportTemplates);
            clicks.set(clicks.get() + 1);
        });
        let count = warnings.clone();
        let import = first.action_handler(saved.clone(), ToolbarAction::ImportTemplates, on.clone(), move || {
            count.set(count.get() + 1);
        });
        let live = other.action_handler(saved.clone(), ToolbarAction::ImportTemplates, on, || panic!("wrong window"));
        assert!(saved.borrow_mut().mark_used_at(0, 10));
        import();
        saved.replace(original.clone());
        assert!(saved.borrow_mut().rename(0, "Changed"));
        import();
        saved.replace(original.clone());
        first.track(|| {});
        import();
        assert_eq!((warnings.get(), calls.get()), (3, 0));
        live();
        assert_eq!(calls.get(), 1);
        assert_eq!(*saved.borrow(), original);
        assert_eq!(&*first.query.borrow(), "missing");
        assert_eq!(other.tool.get(), Some(Tool::Rect));
    }

    #[test]
    fn stale_sort_commands_cannot_undo_a_sort_change_in_another_window() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(saved.add("Review", arrow));
        saved.set_sort_order(TemplateSort::Name);
        let session = TemplateMenuSession::default();
        let checked = session.action_guard(&saved, ToolbarAction::SortTemplates(TemplateSort::Name));
        let reset = session.action_guard(&saved, ToolbarAction::SortTemplates(TemplateSort::Original));
        let apply = session.action_guard(&saved, ToolbarAction::UsePersonalTemplate { index: 0, template: arrow });

        let mut updated = saved.clone();
        assert!(updated.mark_used_at(0, 1));
        assert!(updated.toggle_pinned(0));
        session.refresh(&saved, &updated);
        assert!(checked(&updated) && reset(&updated));

        updated.set_sort_order(TemplateSort::MostUsed);
        session.refresh(&saved, &updated);
        assert!(!checked(&updated));
        assert!(!reset(&updated));
        assert!(apply(&updated));
        let fresh = session.action_guard(&updated, ToolbarAction::SortTemplates(TemplateSort::Original));
        assert!(fresh(&updated));
    }

    #[test]
    fn stale_pin_command_cannot_undo_a_pin_change_in_another_window() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(saved.add("Review", arrow));
        let session = TemplateMenuSession::default();
        let pin = session.action_guard(&saved, ToolbarAction::EditTemplate(TemplateAction::TogglePinned(0)));
        let apply = session.action_guard(&saved, ToolbarAction::UsePersonalTemplate { index: 0, template: arrow });
        assert!(saved.toggle_pinned(0));
        assert!(!pin(&saved));
        assert!(apply(&saved));
    }

    #[test]
    fn filtered_menu_guards_reject_hidden_or_reassigned_slots_including_identical_styles() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        assert!(saved.add("Box", AnnotationTemplate::blue_box()));
        assert!(saved.add("Chosen", arrow));
        assert!(saved.add("Neighbour", arrow));
        for action in [
            ToolbarAction::UsePersonalTemplate { index: 1, template: arrow },
            ToolbarAction::EditTemplate(TemplateAction::Duplicate(1)),
            ToolbarAction::EditTemplate(TemplateAction::TogglePinned(1)),
            ToolbarAction::EditTemplate(TemplateAction::Rename),
            ToolbarAction::EditTemplate(TemplateAction::Remove),
            ToolbarAction::EditTemplate(TemplateAction::Replace(AnnotationTemplate::blue_box())),
        ] {
            let session = TemplateMenuSession::default();
            session.query.replace("Chosen".into());
            session.tool.set(Some(Tool::Arrow));
            let valid = session.action_guard(&saved, action);
            let mut changed = saved.clone();
            changed.set_sort_order(TemplateSort::MostUsed);
            assert!(changed.mark_used_at(2, 9));
            session.refresh(&saved, &changed);
            assert!(valid(&changed));
            session.tool.set(Some(Tool::Rect));
            assert!(!valid(&changed));
            session.tool.set(Some(Tool::Arrow));
            session.query.replace(String::new());
            assert!(changed.remove(1));
            session.refresh(&saved, &changed);
            assert!(!valid(&changed));
            assert!(changed.rename(1, "Chosen"));
            assert!(changed.replace(1, AnnotationTemplate::yellow_highlighter()));
            assert!(!valid(&changed));
        }
    }

    #[test]
    fn personal_template_usage_is_shown_only_on_the_used_source_row() {
        let template = AnnotationTemplate::red_arrow();
        let mut saved = TemplateLibrary::default();
        saved.set_sort_order(TemplateSort::MostUsed);
        assert!(saved.add("Other", template));
        assert!(saved.add("QA {0}", template));
        let rows = |library: &TemplateLibrary| {
            style_sections(Tool::Select, Style::default(), None, library)
                .into_iter()
                .find(|(title, _)| *title == Msg::TemplatePersonal)
                .unwrap()
                .1
        };
        let unused = rows(&saved);
        assert!(saved.mark_used_at(1, 10));
        assert!(saved.mark_used_at(1, 10));
        let used = rows(&saved);
        let count = lumora_core::i18n::trf(Msg::TemplateUseCount, &[&2]);
        assert_eq!(used[0].0, format!("{} · {count}", unused[1].0));
        assert_eq!(used[0].2, ToolbarAction::UsePersonalTemplate { index: 1, template });
        assert_eq!(used[1], unused[0]);
        assert!(saved.menu_groups("Used").is_empty());
    }

    #[test]
    fn rename_targets_the_only_match_and_tracks_the_new_name_and_check_mark() {
        let mut saved = TemplateLibrary::default();
        let current = AnnotationTemplate::blue_box();
        assert!(saved.add("Other", AnnotationTemplate::red_arrow()));
        assert!(saved.add("Beta QA", AnnotationTemplate::yellow_highlighter()));
        assert!(saved.add("Zulu QA {0}", current));
        assert!(saved.toggle_pinned(1));
        assert!(saved.toggle_pinned(2));
        assert!(saved.mark_used_at(1, 10));
        let action = ToolbarAction::EditTemplate(TemplateAction::Rename);
        for (order, _) in TEMPLATE_SORTS {
            let mut library = saved.clone();
            library.set_sort_order(order);
            assert_eq!(template_rename_title(&library.menu_groups("QA"), &library), tr(Msg::TemplateRename));
            let groups = library.menu_groups(" zULu ");
            assert_eq!(
                template_rename_title(&groups, &library),
                lumora_core::i18n::trf(Msg::TemplateRenameNamed, &[&"Zulu QA {0}"])
            );
            assert!(library.rename(groups.only_index().unwrap(), "Alpha QA"));
            assert!(!template_action_visible(action, &library.menu_groups("zulu"), &library));
            let renamed = library.menu_groups("alpha");
            assert!(template_action_visible(action, &renamed, &library));
            assert_eq!(
                template_rename_title(&renamed, &library),
                lumora_core::i18n::trf(Msg::TemplateRenameNamed, &[&"Alpha QA"])
            );
            let (_, rows) = style_sections(Tool::Rect, Style::default(), Some(current), &library)
                .into_iter()
                .find(|(title, _)| *title == Msg::TemplatePersonal)
                .unwrap();
            // The rectangle stays between the arrow and highlighter in every order.
            let checked = 1;
            assert!(rows[checked].0.starts_with("Alpha QA · "));
            assert!(rows[checked].1);
            assert_eq!(rows[checked].2, ToolbarAction::UsePersonalTemplate { index: 2, template: current });
        }
    }

    #[test]
    fn clearing_search_restores_the_checked_template_in_every_sort_order() {
        use lumora_core::{annotate::Editor, Size};

        let mut editor = Editor::new(Size::new(400.0, 240.0));
        let current = AnnotationTemplate::blue_box();
        editor.use_template(current);
        let mut saved = TemplateLibrary::default();
        assert!(saved.add("Z 审阅", AnnotationTemplate::red_arrow()));
        assert!(saved.add("Résumé 🖊", current));
        assert!(saved.add("A 审阅", AnnotationTemplate::red_arrow()));
        assert!(saved.mark_used_at(0, 20));
        assert!(saved.mark_used_at(1, 10));
        assert!(saved.mark_used_at(1, 10));

        for (order, matches, all) in [
            (TemplateSort::Original, [0, 2], [0, 2, 1]),
            (TemplateSort::Recent, [0, 2], [0, 2, 1]),
            (TemplateSort::Name, [2, 0], [2, 0, 1]),
            (TemplateSort::MostUsed, [0, 2], [0, 2, 1]),
        ] {
            saved.set_sort_order(order);
            let (_, rows) = style_sections(editor.tool(), Style::default(), editor.annotation_template(), &saved)
                .into_iter()
                .find(|(title, _)| *title == Msg::TemplatePersonal)
                .unwrap();
            let visible = |query: &str| {
                let groups = saved.menu_groups(query);
                rows.iter()
                    .filter_map(|&(_, checked, action)| {
                        let ToolbarAction::UsePersonalTemplate { index, .. } = action else { return None };
                        template_action_visible(action, &groups, &saved).then_some((index, checked))
                    })
                    .collect::<Vec<_>>()
            };
            let expected = all.map(|i| (i, i == 1));
            assert_eq!(visible(""), expected);
            assert_eq!(visible(" \u{3000}\t"), expected);
            assert_eq!(visible(" \u{3000}审阅\t"), matches.map(|i| (i, false)));
            assert!(visible("missing").is_empty());
            assert_eq!(visible(" ÉSUMé 🖊 "), [(1, true)]);
            assert_eq!(visible(""), expected);
            assert_eq!(editor.annotation_template(), Some(current));
        }
    }

    #[test]
    fn name_order_keeps_filtered_commands_bound_to_the_matching_templates() {
        let mut saved = TemplateLibrary::default();
        let template = AnnotationTemplate::red_arrow();
        for name in ["Z QA", "Hidden", "alpha QA", "pin QA"] {
            assert!(saved.add(name, template));
        }
        assert!(saved.toggle_pinned(3));
        assert!(saved.mark_used_at(0, 20));
        saved.set_sort_order(TemplateSort::Name);
        let groups = saved.menu_groups("qa");
        let (_, items) = style_sections(Tool::Select, Style::default(), None, &saved)
            .into_iter()
            .find(|(title, _)| *title == Msg::TemplatePersonal)
            .unwrap();
        let visible: Vec<_> =
            items.into_iter().map(|(_, _, a)| a).filter(|&a| template_action_visible(a, &groups, &saved)).collect();
        let edit = ToolbarAction::EditTemplate;
        assert_eq!(
            visible,
            [
                ToolbarAction::UsePersonalTemplate { index: 3, template },
                ToolbarAction::UsePersonalTemplate { index: 2, template },
                ToolbarAction::UsePersonalTemplate { index: 0, template },
                edit(TemplateAction::SetDefault),
                edit(TemplateAction::Rename),
                edit(TemplateAction::Remove),
                edit(TemplateAction::Duplicate(3)),
                edit(TemplateAction::TogglePinned(3)),
                edit(TemplateAction::Duplicate(2)),
                edit(TemplateAction::TogglePinned(2)),
                edit(TemplateAction::Duplicate(0)),
                edit(TemplateAction::TogglePinned(0)),
                ToolbarAction::ExportTemplates,
                ToolbarAction::ImportTemplates,
            ]
        );
    }

    #[test]
    fn personal_search_keeps_actions_in_sync_with_visible_source_slots() {
        let mut saved = TemplateLibrary::default();
        let one = AnnotationTemplate::red_arrow();
        let two = AnnotationTemplate::blue_box();
        assert!(saved.add("Hidden", one));
        assert!(saved.add("QA A", two));
        assert!(saved.add("QA B", one));
        assert!(saved.toggle_pinned(2));
        let (_, items) = style_sections(Tool::Arrow, Style::default(), Some(one), &saved)
            .into_iter()
            .find(|(title, _)| *title == Msg::TemplatePersonal)
            .unwrap();
        let visible = |query| {
            let groups = saved.menu_groups(query);
            items.iter().map(|row| row.2).filter(|&a| template_action_visible(a, &groups, &saved)).collect::<Vec<_>>()
        };
        let edit = ToolbarAction::EditTemplate;
        assert_eq!(
            visible("qa"),
            vec![
                ToolbarAction::UsePersonalTemplate { index: 2, template: one },
                ToolbarAction::UsePersonalTemplate { index: 1, template: two },
                edit(TemplateAction::Save(one)),
                edit(TemplateAction::Replace(one)),
                edit(TemplateAction::SetDefault),
                edit(TemplateAction::Rename),
                edit(TemplateAction::Remove),
                edit(TemplateAction::Duplicate(2)),
                edit(TemplateAction::TogglePinned(2)),
                edit(TemplateAction::Duplicate(1)),
                edit(TemplateAction::TogglePinned(1)),
                ToolbarAction::ExportTemplates,
                ToolbarAction::ImportTemplates,
            ]
        );
        assert_eq!(
            items.iter().find(|r| r.2 == edit(TemplateAction::TogglePinned(2))).unwrap().0,
            lumora_core::i18n::trf(Msg::TemplateUnpin, &[&"QA B"])
        );
        assert!(!visible("QA B").contains(&edit(TemplateAction::Replace(one))));
        assert_eq!(
            visible("no match"),
            vec![edit(TemplateAction::Save(one)), ToolbarAction::ExportTemplates, ToolbarAction::ImportTemplates]
        );
        assert_eq!(visible(""), items.iter().map(|row| row.2).collect::<Vec<_>>());
    }

    #[test]
    fn default_badge_and_commands_follow_visible_slots_independently_of_the_active_style() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        let rect = AnnotationTemplate::blue_box();
        assert!(saved.add("Ink", arrow));
        assert!(saved.add("Frame", rect));
        assert!(saved.duplicate(1));
        assert!(saved.set_default_index(Some(1)));
        assert!(saved.toggle_pinned(1));
        saved.set_sort_order(TemplateSort::Name);
        let set = ToolbarAction::EditTemplate(TemplateAction::SetDefault);
        let clear = ToolbarAction::EditTemplate(TemplateAction::ClearDefault);
        let (_, items) = style_sections(Tool::Arrow, Style::default(), Some(arrow), &saved)
            .into_iter()
            .find(|(section, _)| *section == Msg::TemplatePersonal)
            .unwrap();
        for (title, checked, action) in &items {
            if let ToolbarAction::UsePersonalTemplate { index, .. } = *action {
                assert_eq!(title.contains(tr(Msg::TemplateDefault)), index == 1);
                assert_eq!(*checked, index == 0);
            }
        }
        assert!(items.contains(&(tr(Msg::TemplateSetDefault).to_owned(), false, set)));
        assert!(items.contains(&(tr(Msg::TemplateClearDefault).to_owned(), false, clear)));
        for (query, pinned, can_set, can_clear) in [
            ("", false, true, true),
            ("Ink", false, true, false),
            ("Frame", true, false, true),
            ("Missing", false, false, false),
        ] {
            let (groups, _) = filtered_template_groups(&saved, query, None, pinned, TemplateUsageFilter::default());
            assert_eq!(template_action_visible(set, &groups, &saved), can_set);
            assert_eq!(template_action_visible(clear, &groups, &saved), can_clear);
        }
    }

    #[test]
    fn changing_the_default_in_another_window_expires_both_default_commands() {
        let session = TemplateMenuSession::default();
        let mut saved = TemplateLibrary::default();
        assert!(saved.add("First", AnnotationTemplate::red_arrow()));
        assert!(saved.add("Second", AnnotationTemplate::blue_box()));
        assert!(saved.set_default_index(Some(0)));
        let set = session.action_guard(&saved, ToolbarAction::EditTemplate(TemplateAction::SetDefault));
        let clear = session.action_guard(&saved, ToolbarAction::EditTemplate(TemplateAction::ClearDefault));
        assert!(set(&saved) && clear(&saved));
        let mut changed = saved.clone();
        assert!(changed.set_default_index(Some(1)));
        session.refresh(&saved, &changed);
        assert!(!set(&changed) && !clear(&changed));
    }

    #[test]
    fn template_menu_follows_selection_and_slot_state() {
        let one = AnnotationTemplate::blue_box();
        let two = AnnotationTemplate::red_arrow();
        let mut saved = TemplateLibrary::default();
        let menu = |target, current, library: &TemplateLibrary, section| {
            style_sections(target, Style::default(), current, library)
                .into_iter()
                .find(|(title, _)| *title == section)
                .map(|(_, entries)| entries)
                .unwrap_or_default()
        };
        for tool in Tool::ALL.into_iter().filter(|t| *t != Tool::Crop) {
            let entries = menu(tool, None, &saved, Msg::AnnotationTemplates);
            assert_eq!(entries.len(), 3);
            assert!(entries.iter().all(|(_, _, a)| matches!(a, ToolbarAction::UseTemplate(_))));
            let personal = menu(tool, None, &saved, Msg::TemplatePersonal);
            assert_eq!(personal.len(), 2);
            assert_eq!(personal[0].2, ToolbarAction::ExportTemplates);
            assert_eq!(personal[1].2, ToolbarAction::ImportTemplates);
        }
        let edit = ToolbarAction::EditTemplate;
        assert_eq!(menu(Tool::Rect, Some(one), &saved, Msg::TemplatePersonal)[0].2, edit(TemplateAction::Save(one)));
        assert!(saved.add("One {1}", one));
        assert!(saved.add("二", two));
        assert!(style_sections(Tool::Crop, Style::default(), None, &saved).is_empty());
        let items = menu(Tool::Arrow, Some(two), &saved, Msg::TemplatePersonal);
        assert!(items[0].0.starts_with("二 · ") && items[0].1);
        assert_eq!(items[0].2, ToolbarAction::UsePersonalTemplate { index: 1, template: two });
        assert!(items[1].0.starts_with("One {1} · ") && items[1].0.ends_with(&one.color().hex()));
        assert_eq!(items[1].2, ToolbarAction::UsePersonalTemplate { index: 0, template: one });
        assert_eq!(items[2].2, edit(TemplateAction::Save(two)));
        assert_eq!(items[3].2, edit(TemplateAction::Replace(two)));
        let manage = menu(Tool::Select, None, &saved, Msg::TemplatePersonal);
        assert_eq!(manage.len(), 11);
        assert_eq!(manage[2].2, edit(TemplateAction::SetDefault));
        assert_eq!(manage[3].2, edit(TemplateAction::Rename));
        assert_eq!(manage[4].2, edit(TemplateAction::Remove));
        for (position, i) in [1, 0].into_iter().enumerate() {
            let named = &saved.entries()[i];
            let title = lumora_core::i18n::trf(Msg::TemplateDuplicate, &[&named.name]);
            assert!(title.contains(&named.name));
            assert_eq!(manage[5 + 2 * position], (title, false, edit(TemplateAction::Duplicate(i))));
            assert_eq!(manage[6 + 2 * position].2, edit(TemplateAction::TogglePinned(i)));
        }
        assert_eq!(manage[9].2, ToolbarAction::ExportTemplates);
        assert_eq!(manage[10].2, ToolbarAction::ImportTemplates);
        for i in 2..lumora_core::annotate::template::MAX_TEMPLATES {
            assert!(saved.add(&i.to_string(), two));
        }
        let full = menu(Tool::Arrow, Some(two), &saved, Msg::TemplatePersonal);
        assert!(!full.iter().any(|item| item.2 == edit(TemplateAction::Save(two))));
        assert!(full.iter().any(|item| item.2 == edit(TemplateAction::Replace(two))));
        // Keep the action reachable so the editor can explain the capacity limit.
        assert!(full.iter().any(|item| item.2 == edit(TemplateAction::Duplicate(0))));
    }
}
