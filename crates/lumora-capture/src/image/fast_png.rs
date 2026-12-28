//! Bounded fast path for opaque, tightly packed sRGB captures. Other
//! formats keep ImageIO's colour, alpha and metadata handling.

use lumora_core::scroll_capture::output_size_fits;
use png::{BitDepth, ColorType, DeflateCompression, Encoder, Filter, PixelDimensions, SrgbRenderingIntent, Unit};

// The encoder can hold both compressed data and the destination. Keep
// larger images (including long scrolling captures) on the streaming path.
const MAX_PIXELS: usize = 4096 * 2160;
const BLOCK_PIXELS: usize = 16;

pub(super) fn eligible(width: usize, height: usize, scale: f64) -> bool {
    output_size_fits(width, height, 4) && width * height <= MAX_PIXELS && scale.is_finite() && scale <= 4.0
}

/// Read a whole block before writing it because the RGB prefix can overlap
/// the BGRA input. Explicit byte order keeps the shuffle host-independent.
fn pack_pixels(bgra: &mut [u8], mut pixel: usize, end: usize) -> Option<()> {
    const ALPHAS: u64 = 0x0000_00ff_0000_00ff;
    while pixel + BLOCK_PIXELS <= end {
        let src: [u8; BLOCK_PIXELS * 4] = bgra[pixel * 4..][..BLOCK_PIXELS * 4].try_into().unwrap();
        let dst = &mut bgra[pixel * 3..][..BLOCK_PIXELS * 3];
        let mut opaque = ALPHAS;
        for (pair, out) in src.chunks_exact(8).zip(dst.chunks_exact_mut(6)) {
            let pair = u64::from_be_bytes(pair.try_into().unwrap());
            opaque &= pair;
            // B0 G0 R0 A0 B1 G1 R1 A1 → R0 G0 B0 R1 G1 B1 in the low six LE bytes.
            let rgb = (pair >> 40) | ((pair & 0xffff_ff00) << 16);
            out.copy_from_slice(&rgb.to_le_bytes()[..6]);
        }
        if opaque != ALPHAS {
            return None;
        }
        pixel += BLOCK_PIXELS;
    }
    for i in pixel..end {
        let [b, g, r, a] = bgra[i * 4..][..4].try_into().unwrap();
        if a != 255 {
            return None;
        }
        bgra[i * 3..][..3].copy_from_slice(&[r, g, b]);
    }
    Some(())
}

/// Take ownership of the raster so RGB packing needs no second frame.
/// Never discard transparency or encode premultiplied colours as straight RGB.
pub(super) fn encode(width: usize, height: usize, mut bgra: Vec<u8>, scale: f64) -> Option<Vec<u8>> {
    if !eligible(width, height, scale) || bgra.len() != width * height * 4 {
        return None;
    }
    // Pack narrow strips contiguously so every short row doesn't become a scalar tail.
    let pixels = width * height;
    let stride = if width < BLOCK_PIXELS { pixels } else { width };
    let mut pixel = 0;
    while pixel < pixels {
        // Check the original rows, including alpha, before packing overwrites them.
        let (row, rest) = bgra[pixel * 4..].split_at(stride * 4);
        let repeats = rest.chunks_exact(row.len()).take_while(|&next| next == row).count();
        pack_pixels(&mut bgra, pixel, pixel + stride)?;
        let start = pixel * 3;
        pixel += stride;
        for _ in 0..repeats {
            bgra.copy_within(start..start + stride * 3, pixel * 3);
            pixel += stride;
        }
    }
    bgra.truncate(pixels * 3);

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
