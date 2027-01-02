//! Rasterize Unicode with the same flipped AppKit drawing convention as
//! annotation export. The worker receives only premultiplied BGRA pixels.
use super::*;
use objc2_app_kit::{
    NSFontAttributeName, NSForegroundColorAttributeName, NSGraphicsContext, NSMutableParagraphStyle,
    NSParagraphStyleAttributeName, NSStringDrawing,
};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGImageByteOrderInfo};
use objc2_foundation::NSDictionary;

pub(super) fn draw(text: &str, width: usize, height: usize, dark: bool) -> Option<Vec<u8>> {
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
        let font = NSFont::systemFontOfSize_weight((h * 0.48).floor(), weight::SEMIBOLD);
        let color = if dark { NSColor::blackColor() } else { NSColor::whiteColor() };
        let style = NSMutableParagraphStyle::new();
        style.setAlignment(NSTextAlignment::Center);
        style.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        // SAFETY: documented NSString attributes with values of matching types.
        let keys = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName] };
        let attrs = NSDictionary::<NSString, AnyObject>::from_slices(&keys, &[&*font, &*color, &*style]);
        let text = NSString::from_str(text);
        let line = unsafe { text.sizeWithAttributes(Some(&attrs)) }.height.ceil().min(h);
        let rect = cg_rect(Rect::new(8., (h - line) / 2., width as f64 - 16., line));
        let gc = NSGraphicsContext::graphicsContextWithCGContext_flipped(&ctx, true);
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&gc));
        // SAFETY: valid dictionary and live bitmap context above.
        unsafe { text.drawInRect_withAttributes(rect, Some(&attrs)) };
        NSGraphicsContext::restoreGraphicsState_class();
        Some(())
    })?;
    Some(pixels)
}
