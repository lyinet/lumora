//! Common controls and flipped, premultiplied sRGB text surface for image previews.
use super::*;
use objc2_app_kit::NSGraphicsContext;
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGImageByteOrderInfo};

pub(super) fn label(mtm: MainThreadMarker, view: &NSView, frame: Rect, text: &str) -> Retained<NSTextField> {
    let title = NSString::from_str(text);
    let field = NSTextField::labelWithString(&title, mtm);
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
    field.setToolTip(Some(&title));
    field.setFrame(cg_rect(frame));
    view.addSubview(&field);
    field
}

pub(super) fn field(
    mtm: MainThreadMarker,
    view: &NSView,
    frame: Rect,
    hint: &str,
    value: &str,
) -> Retained<NSTextField> {
    let input = NSTextField::textFieldWithString(&NSString::from_str(value), mtm);
    input.setFrame(cg_rect(frame));
    input.setAccessibilityLabel(Some(&NSString::from_str(hint)));
    view.addSubview(&input);
    input
}

pub(super) fn bitmap(width: usize, height: usize, draw: impl FnOnce()) -> Option<Vec<u8>> {
    let mut pixels = vec![0; width * height * 4];
    objc2::rc::autoreleasepool(|_| {
        let space = CGColorSpace::with_name(Some(unsafe { objc2_core_graphics::kCGColorSpaceSRGB }))?;
        let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
        // SAFETY: the buffer stays alive and fixed until the graphics context
        // and all temporary AppKit objects have left the autorelease pool.
        let ctx = unsafe {
            CGBitmapContextCreate(pixels.as_mut_ptr().cast(), width, height, 8, width * 4, Some(&space), info)
        }?;
        let h = height as f64;
        CGContext::translate_ctm(Some(&ctx), 0., h);
        CGContext::scale_ctm(Some(&ctx), 1., -1.);
        let gc = NSGraphicsContext::graphicsContextWithCGContext_flipped(&ctx, true);
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&gc));
        draw();
        NSGraphicsContext::restoreGraphicsState_class();
        Some(())
    })?;
    Some(pixels)
}
