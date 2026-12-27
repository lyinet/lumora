//! Bounded fast path for opaque, tightly packed sRGB captures. Other
//! formats keep ImageIO's colour, alpha and metadata handling.

use lumora_core::scroll_capture::output_size_fits;
use png::{BitDepth, ColorType, DeflateCompression, Encoder, Filter, PixelDimensions, SrgbRenderingIntent, Unit};

// The encoder can hold both compressed data and the destination. Keep
// larger images (including long scrolling captures) on the streaming path.
const MAX_PIXELS: usize = 4096 * 2160;

pub(super) fn eligible(width: usize, height: usize, scale: f64) -> bool {
    output_size_fits(width, height, 4) && width * height <= MAX_PIXELS && scale.is_finite() && scale <= 4.0
}

/// Take ownership of the raster so RGB packing needs no second frame.
/// Never discard transparency or encode premultiplied colours as straight RGB.
pub(super) fn encode(width: usize, height: usize, mut bgra: Vec<u8>, scale: f64) -> Option<Vec<u8>> {
    if !eligible(width, height, scale) || bgra.len() != width * height * 4 {
        return None;
    }
    for i in 0..width * height {
        let src = i * 4;
        let [b, g, r, a] = bgra[src..src + 4].try_into().unwrap();
        if a != 255 {
            return None;
        }
        bgra[i * 3..i * 3 + 3].copy_from_slice(&[r, g, b]);
    }
    bgra.truncate(width * height * 3);

    let ppm = (72.0 * scale.max(1.0) / 0.0254).round() as u32;
    let mut bytes = Vec::new();
    let mut encoder = Encoder::new(&mut bytes, width as u32, height as u32);
    encoder.set_color(ColorType::Rgb);
    encoder.set_depth(BitDepth::Eight);
    encoder.set_source_srgb(SrgbRenderingIntent::Perceptual);
    encoder.set_pixel_dims(Some(PixelDimensions { xppu: ppm, yppu: ppm, unit: Unit::Meter }));
    // Vertical differences exploit repeated screenshot rows without scoring
    // five filters per row. Level 1 still compresses repeated text and panels.
    encoder.set_filter(Filter::Up);
    encoder.set_deflate_compression(DeflateCompression::Level(1));
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&bgra).ok()?;
    writer.finish().ok()?;
    Some(bytes)
}
