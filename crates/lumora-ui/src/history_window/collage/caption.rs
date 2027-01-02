//! Rasterize Unicode with the same flipped AppKit drawing convention as
//! annotation export. The worker receives only premultiplied BGRA pixels.
use super::*;
use objc2_app_kit::{
    NSFontAttributeName, NSForegroundColorAttributeName, NSMutableParagraphStyle, NSParagraphStyleAttributeName,
    NSStringDrawing,
};
use objc2_foundation::NSDictionary;

pub(super) fn draw(text: &str, width: usize, height: usize, dark: bool) -> Option<Vec<u8>> {
    super::super::image_controls::bitmap(width, height, || {
        let h = height as f64;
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
        // SAFETY: valid dictionary and live bitmap context above.
        unsafe { text.drawInRect_withAttributes(rect, Some(&attrs)) };
    })
}
