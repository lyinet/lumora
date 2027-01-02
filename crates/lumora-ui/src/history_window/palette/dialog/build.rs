use super::*;
use canvas::Canvas;

const WIDTH: f64 = 666.;
const HEIGHT: f64 = 424.;

pub(in crate::history_window::palette) fn run(
    mtm: MainThreadMarker,
    panel: Panel,
    copy: fn(&str) -> bool,
) -> Result<(), Msg> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryPalette)));
    alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryPaletteHelp)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryTranslateClose)));
    let view = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., WIDTH, HEIGHT)));
    let label = |x, y, w, h| {
        let field = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        field.setFrame(cg_rect(Rect::new(x, y, w, h)));
        field.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        view.addSubview(&field);
        field
    };
    let menu = |y, key| {
        let frame = cg_rect(Rect::new(0., y, 242., 28.));
        let popup = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), frame, false);
        popup.setAccessibilityLabel(Some(&NSString::from_str(tr(key))));
        view.addSubview(&popup);
        popup
    };
    let field = |x, key, value: Rgb8| {
        let input = NSTextField::textFieldWithString(&NSString::from_str(&value.hex()), mtm);
        input.setFrame(cg_rect(Rect::new(x, 130., 102., 28.)));
        input.setAccessibilityLabel(Some(&NSString::from_str(tr(key))));
        view.addSubview(&input);
        input
    };
    let (w, h) = panel.image.dimensions();
    let scale = (336. / w as f64).min(248. / h as f64);
    let (width, height) = ((w as f64 * scale).max(1.), (h as f64 * scale).max(1.));
    let frame = cg_rect(Rect::new((336. - width) / 2., 172. + (248. - height) / 2., width, height));
    let preview = image(panel.image.preview()).ok_or(Msg::HistoryLongDecode)?;
    let source = NSImageView::imageViewWithImage(&preview, mtm);
    source.setImageScaling(NSImageScaling::ScaleAxesIndependently);
    source.setFrame(frame);
    view.addSubview(&source);
    let loupe = NSImageView::initWithFrame(NSImageView::alloc(mtm), cg_rect(Rect::new(352., 312., 108., 108.)));
    loupe.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistoryPaletteGrid))));
    view.addSubview(&loupe);
    let point = label(472., 378., 194., 24.);
    let sample = label(472., 332., 194., 32.);
    sample.setAlignment(NSTextAlignment::Center);
    sample.setDrawsBackground(true);
    sample.setFont(Some(&NSFont::systemFontOfSize_weight(18., weight::SEMIBOLD)));
    let values = [272., 236., 200.].map(|y| label(352., y, 196., 22.));
    let example = label(0., 93., 134., 26.);
    example.setAlignment(NSTextAlignment::Center);
    example.setDrawsBackground(true);
    set(&example, tr(Msg::HistoryPaletteExample));
    let result = label(148., 94., 518., 24.);
    let status = label(0., 0., WIDTH, 21.);
    if panel.library.is_none() {
        set(&status, tr(Msg::HistoryPaletteRead));
    }

    let mut buttons = Vec::new();
    let mut button = |x, y, w, key, action| {
        // SAFETY: attach the target once the controls have an owner.
        let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(tr(key)), None, None, mtm) };
        b.setFrame(cg_rect(Rect::new(x, y, w, 30.)));
        view.addSubview(&b);
        buttons.push((action, b));
    };
    for (y, key, format) in [
        (268., Msg::HistoryPaletteCopyHex, Format::Hex),
        (232., Msg::HistoryPaletteCopyRgb, Format::Rgb),
        (196., Msg::HistoryPaletteCopyHsl, Format::Hsl),
    ] {
        button(552., y, 114., key, Action::Copy(format));
    }
    button(0., 129., 108., Msg::HistoryPaletteText, Action::Text);
    let text = field(110., Msg::HistoryPaletteText, panel.text);
    button(224., 129., 164., Msg::HistoryPaletteBackground, Action::Background);
    let background = field(390., Msg::HistoryPaletteBackground, panel.background);
    button(504., 129., 162., Msg::HistoryPaletteCheck, Action::Check);
    let palettes = menu(57., Msg::HistoryPaletteList);
    let colors = menu(24., Msg::HistoryPaletteColors);
    for (x, w, a, b) in [
        (248., 138., (Msg::HistoryPaletteNew, Action::New), (Msg::HistoryPaletteAdd, Action::Add)),
        (388., 136., (Msg::HistoryPaletteRename, Action::Rename), (Msg::HistoryPaletteReplace, Action::Replace)),
        (526., 140., (Msg::HistoryPaletteDelete, Action::Delete), (Msg::HistoryPaletteRemove, Action::Remove)),
    ] {
        button(x, 56., w, a.0, a.1);
        button(x, 23., w, b.0, b.1);
    }
    let controls = Rc::new(Controls {
        mtm,
        panel: RefCell::new(panel),
        copy,
        loupe,
        point,
        sample,
        values,
        text,
        background,
        example,
        result,
        palettes,
        colors,
        status,
        buttons,
    });
    let canvas = Canvas::new(mtm, frame, &controls);
    canvas.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistoryPaletteHelp))));
    view.addSubview(&canvas);
    let mut targets = Vec::new();
    let mut bind = |control: &objc2_app_kit::NSControl, action| {
        let weak = Rc::downgrade(&controls);
        let target = ActionTarget::new(mtm, move |_| {
            if let Some(c) = weak.upgrade() {
                c.perform(action);
            }
        });
        // SAFETY: targets remain live for the duration of the modal loop.
        unsafe {
            control.setTarget(Some(&target));
            control.setAction(Some(ActionTarget::action()));
        }
        targets.push(target);
    };
    for (action, button) in &controls.buttons {
        bind(button, *action);
    }
    bind(&controls.palettes, Action::Switch);
    bind(&controls.colors, Action::Choose);
    for input in [&controls.text, &controls.background] {
        unsafe { input.setDelegate(Some(ProtocolObject::from_ref(&*canvas))) };
    }
    alert.setAccessoryView(Some(&view));
    alert.window().setInitialFirstResponder(Some(&canvas));
    controls.refresh_library();
    controls.refresh_sample();
    controls.check();
    alert.runModal();
    Ok(())
}
