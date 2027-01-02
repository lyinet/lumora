//! Image utilities: cropping, raw pixel access for the loupe, and PNG/JPEG
//! encoding with Retina DPI metadata.

mod fast_png;
mod long_png;
mod metadata;
pub use long_png::{write_collage_png, write_long_png, write_watermark_png};
pub use metadata::validate_screenshot_png;

use std::path::Path;

use lumora_core::color::Rgb8;
use lumora_core::geometry::Rect;
use lumora_core::scroll_capture::output_size_fits;
use objc2_core_foundation::{CFData, CFDictionary, CFMutableData, CFNumber, CFRetained, CFString, CFType, CFURL};
use objc2_core_graphics::{CGDataProvider, CGImage, CGImageByteOrderInfo};
use objc2_image_io::{kCGImagePropertyDPIHeight, kCGImagePropertyDPIWidth, CGImageDestination, CGImageSource};

use crate::content::rect_to_cg;
use crate::CaptureError;

/// Pixel dimensions of an image.
pub fn pixel_size(image: &CGImage) -> (usize, usize) {
    (CGImage::width(Some(image)), CGImage::height(Some(image)))
}

/// Crop `image` (which shows `image_frame` in global points) to `rect`
/// (global points). The rect is clipped to the image and aligned outward to
/// whole pixels so the result is never blurry.
pub fn crop(image: &CGImage, image_frame: Rect, rect: Rect) -> Result<CFRetained<CGImage>, CaptureError> {
    let (pw, _) = pixel_size(image);
    let scale = if image_frame.width() > 0.0 { pw as f64 / image_frame.width() } else { 1.0 };
    let clipped = rect.intersection(&image_frame).ok_or(CaptureError::Empty)?;
    let local = clipped.relative_to(&image_frame);
    let px = Rect::new(local.min_x() * scale, local.min_y() * scale, local.width() * scale, local.height() * scale)
        .integral(1.0);
    CGImage::with_image_in_rect(Some(image), rect_to_cg(px)).ok_or(CaptureError::Empty)
}

/// One display's contribution to a stitched capture.
pub struct StitchPart<'a> {
    pub image: &'a CGImage,
    /// Global frame (points) the image shows.
    pub frame: Rect,
    /// Region to take (global points).
    pub area: Rect,
    /// Destination in output pixels (y down).
    pub dest: Rect,
}

/// Compose a `width`×`height` image from parts of several display frames
/// (a selection spanning displays). Uncovered pixels are transparent.
pub fn stitch(width: u32, height: u32, parts: &[StitchPart<'_>]) -> Result<CFRetained<CGImage>, CaptureError> {
    use objc2_core_graphics::{CGBitmapContextCreateImage, CGContext, CGInterpolationQuality};
    let ctx = bgra_context(width as usize, height as usize)?;
    CGContext::set_interpolation_quality(Some(&ctx), CGInterpolationQuality::High);
    let h = f64::from(height);
    for p in parts {
        let piece = crop(p.image, p.frame, p.area)?;
        // CG draws in a y-up space.
        let r = Rect::new(p.dest.min_x(), h - p.dest.max_y(), p.dest.width(), p.dest.height());
        CGContext::draw_image(Some(&ctx), rect_to_cg(r), Some(&piece));
    }
    CGBitmapContextCreateImage(Some(&ctx)).ok_or(CaptureError::Empty)
}

// Empty frames can be retried. Only a permanent size failure should
// stop a scrolling capture. output_size_fits checks both multiplications.
fn bgra_len(width: usize, height: usize) -> Result<usize, CaptureError> {
    if width == 0 || height == 0 {
        return Err(CaptureError::Empty);
    }
    if !output_size_fits(width, height, 4) {
        return Err(CaptureError::ImageTooLarge);
    }
    Ok(width * height * 4)
}

/// 8-bit premultiplied BGRA bitmap context of `width`×`height` (sRGB) with a
/// buffer CG allocates.
fn bgra_context(width: usize, height: usize) -> Result<CFRetained<objc2_core_graphics::CGContext>, CaptureError> {
    use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGImageAlphaInfo};
    bgra_len(width, height)?;
    let space = CGColorSpace::with_name(Some(unsafe { objc2_core_graphics::kCGColorSpaceSRGB }))
        .or_else(CGColorSpace::new_device_rgb)
        .ok_or_else(|| CaptureError::Framework("no colour space".into()))?;
    let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    // SAFETY: null data lets CG allocate; CG computes the row bytes.
    unsafe { CGBitmapContextCreate(std::ptr::null_mut(), width, height, 8, 0, Some(&space), info) }
        .ok_or_else(|| CaptureError::Framework("could not create bitmap context".into()))
}

/// The image's pixels as tightly packed 8-bit BGRA rows (scrolling capture
/// compares and stitches these). `None` if the pixels are unavailable.
pub fn bgra_pixels(image: &CGImage) -> Option<(usize, usize, Vec<u8>)> {
    try_bgra_pixels(image).ok()
}

/// As [`bgra_pixels`], preserving the distinction between a permanent size
/// limit and a transient failure to read a frame.
pub fn try_bgra_pixels(image: &CGImage) -> Result<(usize, usize, Vec<u8>), CaptureError> {
    use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo};
    let (w, h) = pixel_size(image);
    let len = bgra_len(w, h)?;
    let mut out = vec![0; len];
    let space = CGColorSpace::with_name(Some(unsafe { objc2_core_graphics::kCGColorSpaceSRGB }))
        .or_else(CGColorSpace::new_device_rgb)
        .ok_or_else(|| CaptureError::Framework("no colour space".into()))?;
    let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    // SAFETY: `out` remains allocated and unmoved while the context exists.
    // Core Graphics writes into this caller-owned buffer and does not free it.
    let ctx = unsafe { CGBitmapContextCreate(out.as_mut_ptr().cast(), w, h, 8, w * 4, Some(&space), info) }
        .ok_or_else(|| CaptureError::Framework("could not create bitmap context".into()))?;
    CGContext::draw_image(Some(&ctx), rect_to_cg(Rect::new(0.0, 0.0, w as f64, h as f64)), Some(image));
    drop(ctx);
    Ok((w, h, out))
}

/// An image from tightly packed 8-bit premultiplied BGRA rows (the
/// [`bgra_pixels`] layout).
pub fn from_bgra(width: usize, height: usize, data: &[u8]) -> Result<CFRetained<CGImage>, CaptureError> {
    use objc2_core_graphics::{CGBitmapContextCreateImage, CGBitmapContextGetBytesPerRow, CGBitmapContextGetData};
    if data.len() != bgra_len(width, height)? {
        return Err(CaptureError::Empty);
    }
    // CG owns the buffer, so the image's copy-on-write stays valid.
    let ctx = bgra_context(width, height)?;
    let base = CGBitmapContextGetData(Some(&ctx)) as *mut u8;
    let stride = CGBitmapContextGetBytesPerRow(Some(&ctx));
    if base.is_null() || stride < width * 4 {
        return Err(CaptureError::Empty);
    }
    for (y, row) in data.chunks_exact(width * 4).enumerate() {
        // SAFETY: row `y` of the context's `height × stride` buffer.
        unsafe { std::ptr::copy_nonoverlapping(row.as_ptr(), base.add(y * stride), width * 4) };
    }
    CGBitmapContextCreateImage(Some(&ctx)).ok_or(CaptureError::Empty)
}

/// A CPU copy of an image's pixels, used to read colours under the loupe.
pub struct PixelBuffer {
    data: CFRetained<CFData>,
    width: usize,
    height: usize,
    bytes_per_row: usize,
    bytes_per_pixel: usize,
    /// True for BGRA byte order (little-endian 32-bit, alpha first).
    bgra: bool,
}

impl std::fmt::Debug for PixelBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PixelBuffer").field("width", &self.width).field("height", &self.height).finish()
    }
}

impl PixelBuffer {
    /// Copy the pixels out of `image`. Returns `None` for formats other than
    /// 8-bit-per-channel RGBA/BGRA (ScreenCaptureKit delivers BGRA).
    pub fn from_image(image: &CGImage) -> Option<PixelBuffer> {
        if CGImage::bits_per_component(Some(image)) != 8 {
            return None;
        }
        let bytes_per_pixel = CGImage::bits_per_pixel(Some(image)) / 8;
        if bytes_per_pixel < 3 {
            return None;
        }
        let provider = CGImage::data_provider(Some(image))?;
        let data = CGDataProvider::data(Some(&provider))?;
        let bgra = CGImage::byte_order_info(Some(image)) == CGImageByteOrderInfo::Order32Little;
        Some(PixelBuffer {
            data,
            width: CGImage::width(Some(image)),
            height: CGImage::height(Some(image)),
            bytes_per_row: CGImage::bytes_per_row(Some(image)),
            bytes_per_pixel,
            bgra,
        })
    }

    pub fn width(&self) -> usize {
        self.width
    }
    pub fn height(&self) -> usize {
        self.height
    }

    /// Colour at pixel `(x, y)`, or `None` out of bounds.
    pub fn pixel(&self, x: usize, y: usize) -> Option<Rgb8> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let len = self.data.length() as usize;
        let offset = y * self.bytes_per_row + x * self.bytes_per_pixel;
        if offset + 4 > len {
            return None;
        }
        // SAFETY: `byte_ptr` points at `len` bytes owned by `self.data`,
        // and the slice stays within bounds (checked above).
        let bytes = unsafe { std::slice::from_raw_parts(self.data.byte_ptr().add(offset), 4) };
        Rgb8::from_pixel(bytes, self.bgra)
    }
}

/// Use the fast encoder only for standard 8-bit sRGB rasters. Draw the
/// visible image at 1:1 so a crop, decode array or padded provider cannot
/// expose pixels outside the selection. Preserve other colour profiles.
fn fast_png_bytes(image: &CGImage, scale: f64) -> Option<Vec<u8>> {
    use objc2_core_graphics::{kCGColorSpaceSRGB, CGColorSpace};
    let (w, h) = pixel_size(image);
    if !fast_png::eligible(w, h, scale)
        || CGImage::bits_per_component(Some(image)) != 8
        || CGImage::bits_per_pixel(Some(image)) != 32
        || CGImage::is_mask(Some(image))
    {
        return None;
    }
    let space = CGImage::color_space(Some(image))?;
    // SAFETY: the system constant is a valid static colour-space name.
    if &*CGColorSpace::name(Some(&space))? != unsafe { kCGColorSpaceSRGB } {
        return None;
    }
    let (_, _, pixels) = try_bgra_pixels(image).ok()?;
    fast_png::encode(w, h, pixels, scale)
}

#[derive(Clone, Copy)]
enum Format {
    Png,
    Jpeg(u8),
}

impl Format {
    fn uti(self) -> CFRetained<CFString> {
        CFString::from_static_str(match self {
            Self::Png => "public.png",
            Self::Jpeg(_) => "public.jpeg",
        })
    }

    fn add(self, dest: &CGImageDestination, image: &CGImage, scale: f64) {
        use objc2_core_graphics::CGColor;
        use objc2_image_io::{kCGImageDestinationBackgroundColor, kCGImageDestinationLossyCompressionQuality};

        let dpi = CFNumber::new_f64(72.0 * scale.max(1.0));
        // SAFETY: ImageIO defines these static CFString keys.
        let (x, y) = unsafe { (kCGImagePropertyDPIWidth, kCGImagePropertyDPIHeight) };
        let props = match self {
            Self::Png => CFDictionary::<CFString, CFType>::from_slices(&[x, y], &[&dpi, &dpi]),
            Self::Jpeg(percent) => {
                let quality = CFNumber::new_f64(f64::from(percent.min(100)) / 100.0);
                // Let ImageIO composite transparency without allocating another raster.
                let white = CGColor::new_srgb(1.0, 1.0, 1.0, 1.0);
                // SAFETY: these static keys expect a CFNumber and a CGColor respectively.
                let keys =
                    unsafe { [x, y, kCGImageDestinationLossyCompressionQuality, kCGImageDestinationBackgroundColor] };
                CFDictionary::<CFString, CFType>::from_slices(&keys, &[&dpi, &dpi, &quality, &white])
            }
        };
        // SAFETY: the dictionary retains its correctly typed values.
        unsafe { dest.add_image(image, Some(props.as_opaque())) };
    }
}

/// Encode a PNG atomically with Retina DPI metadata (72 × scale).
pub fn write_png(image: &CGImage, path: &Path, scale: f64) -> Result<(), CaptureError> {
    write_image(image, path, scale, Format::Png)
}

/// Encode a JPEG atomically. Quality is a percentage capped at 100.
/// Transparent pixels are composited over white.
pub fn write_jpeg(image: &CGImage, path: &Path, scale: f64, quality: u8) -> Result<(), CaptureError> {
    write_image(image, path, scale, Format::Jpeg(quality))
}

fn write_image(image: &CGImage, path: &Path, scale: f64, format: Format) -> Result<(), CaptureError> {
    use std::io::{Error, Write};
    let (width, height) = pixel_size(image);
    if !output_size_fits(width, height, 4) {
        return Err(CaptureError::ImageTooLarge);
    }
    lumora_core::lumora_doc::write_atomic_with(path, |tmp, file| {
        if let Format::Png = format {
            if let Some(bytes) = fast_png_bytes(image, scale) {
                return file.write_all(&bytes);
            }
        }
        let url = CFURL::from_file_path(tmp).ok_or_else(|| Error::other("invalid path"))?;
        // SAFETY: valid URL and UTI; options may be NULL.
        let dest = unsafe { CGImageDestination::with_url(&url, &format.uti(), 1, None) }
            .ok_or_else(|| Error::other("cannot create file"))?;
        format.add(&dest, image, scale);
        // SAFETY: one image was added. Drop the destination before rename.
        if !unsafe { dest.finalize() } {
            return Err(Error::other("encoding failed"));
        }
        Ok(())
    })
    .map_err(|e| CaptureError::Write { path: path.display().to_string(), reason: e.to_string() })
}

/// Encode a PNG in memory with the same metadata as [`write_png`].
pub fn png_bytes(image: &CGImage, scale: f64) -> Result<Vec<u8>, CaptureError> {
    image_bytes(image, scale, Format::Png)
}

/// In-memory equivalent of [`write_jpeg`].
pub fn jpeg_bytes(image: &CGImage, scale: f64, quality: u8) -> Result<Vec<u8>, CaptureError> {
    image_bytes(image, scale, Format::Jpeg(quality))
}

fn image_bytes(image: &CGImage, scale: f64, format: Format) -> Result<Vec<u8>, CaptureError> {
    let err = || {
        CaptureError::Framework(
            match format {
                Format::Png => "PNG encoding failed",
                Format::Jpeg(_) => "JPEG encoding failed",
            }
            .into(),
        )
    };
    let (width, height) = pixel_size(image);
    if !output_size_fits(width, height, 4) {
        return Err(CaptureError::ImageTooLarge);
    }
    if let Format::Png = format {
        if let Some(bytes) = fast_png_bytes(image, scale) {
            return Ok(bytes);
        }
    }
    let data = CFMutableData::new(None, 0).ok_or_else(err)?;
    // SAFETY: valid mutable data and UTI; options may be NULL.
    let dest = unsafe { CGImageDestination::with_data(&data, &format.uti(), 1, None) }.ok_or_else(err)?;
    format.add(&dest, image, scale);
    // SAFETY: one image was added.
    if !unsafe { dest.finalize() } {
        return Err(err());
    }
    drop(dest);
    Ok(data.to_vec())
}

/// Decode PNG (or any ImageIO-readable) bytes into an image.
pub fn decode_image(bytes: &[u8]) -> Option<CFRetained<CGImage>> {
    let data = CFData::from_bytes(bytes);
    // SAFETY: valid data; options may be NULL.
    let source = unsafe { CGImageSource::with_data(&data, None) }?;
    // SAFETY: index 0 of a valid source; options may be NULL.
    unsafe { source.image_at_index(0, None) }
}

/// ImageIO options for a thumbnail at most `max_px` on its longer side
/// (always decoded from the full image, EXIF orientation applied).
fn thumbnail_options(max_px: u32) -> CFRetained<CFDictionary<CFString, CFType>> {
    use objc2_core_foundation::CFBoolean;
    use objc2_image_io::{
        kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
        kCGImageSourceThumbnailMaxPixelSize,
    };
    let size = CFNumber::new_i32(max_px.clamp(16, 8192) as i32);
    let yes: &CFType = CFBoolean::new(true);
    // SAFETY: the ImageIO option keys are valid static CFStrings.
    let keys: [&CFString; 3] = unsafe {
        [
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceThumbnailMaxPixelSize,
            kCGImageSourceCreateThumbnailWithTransform,
        ]
    };
    let values: [&CFType; 3] = [yes, &size, yes];
    CFDictionary::<CFString, CFType>::from_slices(&keys, &values)
}

/// Reuse immutable ImageIO options across a batch. Each file or document
/// still gets its own source, so a failed decode cannot taint the next one.
pub struct Thumbnailer {
    options: CFRetained<CFDictionary<CFString, CFType>>,
}

impl Thumbnailer {
    pub fn new(max_px: u32) -> Self {
        Self { options: thumbnail_options(max_px) }
    }

    /// Downscale a file with its EXIF orientation applied.
    pub fn file(&self, path: &Path) -> Option<CFRetained<CGImage>> {
        let url = CFURL::from_file_path(path)?;
        // SAFETY: valid URL; options may be NULL.
        let source = unsafe { CGImageSource::with_url(&url, None) }?;
        // SAFETY: index 0 of a valid source, with typed thumbnail options.
        unsafe { source.thumbnail_at_index(0, Some(self.options.as_opaque())) }
    }

    /// Downscale encoded bytes, including the PNG in a Lumora document.
    pub fn data(&self, bytes: &[u8]) -> Option<CFRetained<CGImage>> {
        let data = CFData::from_bytes(bytes);
        // SAFETY: valid data; options may be NULL.
        let source = unsafe { CGImageSource::with_data(&data, None) }?;
        // SAFETY: as in `file`.
        unsafe { source.thumbnail_at_index(0, Some(self.options.as_opaque())) }
    }
}

/// A downscaled copy of the image file at `path` (PNG, JPEG, …), at most
/// `max_px` on its longer side, without decoding the full image first.
pub fn thumbnail_file(path: &Path, max_px: u32) -> Option<CFRetained<CGImage>> {
    Thumbnailer::new(max_px).file(path)
}

/// Like [`thumbnail_file`], from encoded bytes (a `.lumora`'s PNG).
pub fn thumbnail_data(bytes: &[u8], max_px: u32) -> Option<CFRetained<CGImage>> {
    Thumbnailer::new(max_px).data(bytes)
}

/// Decode the image file at `path` with its backing scale, read from the
/// DPI Lumora writes (`72 × scale`); 1× when the file has none.
pub fn read_file(path: &Path) -> Option<(CFRetained<CGImage>, f64)> {
    let url = CFURL::from_file_path(path)?;
    // SAFETY: valid URL; options may be NULL.
    let source = unsafe { CGImageSource::with_url(&url, None) }?;
    // SAFETY: index 0 of a valid source; options may be NULL.
    let image = unsafe { source.image_at_index(0, None) }?;
    // SAFETY: as above.
    let dpi = unsafe { source.properties_at_index(0, None) }.and_then(|props| {
        // SAFETY: image properties are a CFString-keyed dictionary.
        let props = unsafe { CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(props) };
        // SAFETY: valid static key.
        let v = props.get(unsafe { kCGImagePropertyDPIWidth })?;
        v.downcast_ref::<CFNumber>()?.as_f64()
    });
    Some((image, lumora_core::history::scale_for_dpi(dpi)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_size_distinguishes_empty_frames_from_permanent_limits() {
        for (w, h) in [(0, 0), (0, 1), (usize::MAX, 0)] {
            assert!(matches!(bgra_len(w, h), Err(CaptureError::Empty)));
        }
        assert_eq!(bgra_len(8192, 16384).unwrap(), 512 * 1024 * 1024);
        for (w, h) in [(8192, 16385), (usize::MAX, 1), (usize::MAX, 2)] {
            assert!(matches!(bgra_len(w, h), Err(CaptureError::ImageTooLarge)));
        }
    }

    #[test]
    fn oversized_bgra_is_rejected_before_context_creation() {
        for (w, h) in [(8192, 16385), (usize::MAX, 2)] {
            assert!(matches!(from_bgra(w, h, &[]), Err(CaptureError::ImageTooLarge)));
        }
        assert!(matches!(from_bgra(0, 1, &[]), Err(CaptureError::Empty)));
        assert!(matches!(from_bgra(2, 1, &[0; 4]), Err(CaptureError::Empty)));
    }

    #[test]
    fn png_fast_path_respects_crops_and_defers_transparency() {
        let pixels = [0, 0, 255, 255, 255, 0, 0, 255, 0, 255, 0, 255];
        let image = from_bgra(3, 1, &pixels).unwrap();
        let cropped = crop(&image, Rect::new(0., 0., 3., 1.), Rect::new(1., 0., 1., 1.)).unwrap();
        let bytes = fast_png_bytes(&cropped, 2.0).unwrap();
        assert_eq!(try_bgra_pixels(&decode_image(&bytes).unwrap()).unwrap().2, &pixels[4..8]);
        let clear = from_bgra(1, 1, &[0; 4]).unwrap();
        assert!(fast_png_bytes(&clear, 2.0).is_none());
        let decoded = decode_image(&png_bytes(&clear, 2.0).unwrap()).unwrap();
        assert_eq!(try_bgra_pixels(&decoded).unwrap().2, [0; 4]);
    }

    #[test]
    fn thumbnailer_recovers_after_a_bad_entry_and_bounds_both_axes() {
        let decoder = Thumbnailer::new(48);
        let dir = lumora_core::lumora_doc::temp_path_for(&std::env::temp_dir().join("thumbnail-test"));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("cached.png");
        assert!(decoder.file(&path).is_none());
        std::fs::write(&path, b"bad cache").unwrap();
        assert!(decoder.file(&path).is_none());
        for (w, h) in [(192, 96), (96, 192)] {
            let image = from_bgra(w, h, &vec![255; w * h * 4]).unwrap();
            let png = png_bytes(&image, 2.0).unwrap();
            let reduced = decoder.data(&png).unwrap();
            assert_eq!(pixel_size(&reduced), (w / 4, h / 4));
            let bytes = png_bytes(&reduced, 1.0).unwrap();
            lumora_core::history::write_thumbnail(&path, &bytes).unwrap();
            let cached = decoder.file(&path).unwrap();
            assert_eq!(try_bgra_pixels(&cached).unwrap(), try_bgra_pixels(&reduced).unwrap());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn jpeg_uses_white_for_alpha_and_replaces_files_with_retina_dpi() {
        let dir = std::env::temp_dir().join(format!("lumora-jpeg-test-{}", std::process::id()));
        let file = dir.join("capture.jpg");
        let clear = from_bgra(16, 16, &[0; 16 * 16 * 4]).unwrap();
        let bytes = jpeg_bytes(&clear, 2.0, 90).unwrap();
        assert!(bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9]));
        let decoded = decode_image(&bytes).unwrap();
        assert!(try_bgra_pixels(&decoded).unwrap().2.iter().all(|&c| c >= 250));
        write_jpeg(&clear, &file, 1.0, 0).unwrap();
        let tall = from_bgra(16, 32, &[255; 16 * 32 * 4]).unwrap();
        write_jpeg(&tall, &file, 2.0, 255).unwrap();
        let (image, scale) = read_file(&file).unwrap();
        assert_eq!(pixel_size(&image), (16, 32));
        assert_eq!(scale, 2.0);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn atomic_image_io_replaces_png_and_preserves_retina_scale() {
        let dir = std::env::temp_dir().join(format!("lumora-png-test-{}", std::process::id()));
        let file = dir.join("capture.png");
        let first = from_bgra(1, 1, &[255; 4]).unwrap();
        write_png(&first, &file, 1.0).unwrap();
        let tall = from_bgra(2, 128, &[255; 2 * 128 * 4]).unwrap();
        write_png(&tall, &file, 2.0).unwrap();
        let (image, scale) = read_file(&file).unwrap();
        assert_eq!(pixel_size(&image), (2, 128));
        assert_eq!(scale, 2.0);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_file(&file).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
