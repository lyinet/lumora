//! Trim a recording (AVAssetExportSession, passthrough) and turn a range of
//! it into an animated GIF (AVAssetImageGenerator + ImageIO).
//!
//! Everything here blocks; call it from a worker thread. Both exports check
//! a cancel flag and report progress (0…1) through a callback.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use lumora_core::clip::{GifPlan, TrimRange};
use objc2_av_foundation::{
    AVAsset, AVAssetExportPresetHighestQuality, AVAssetExportPresetPassthrough, AVAssetExportSession,
    AVAssetImageGenerator, AVFileTypeMPEG4, AVFileTypeQuickTimeMovie, AVMediaTypeVideo,
};
use objc2_core_foundation::{CFDictionary, CFMutableData, CFNumber, CFRetained, CFString, CFType, CGSize, CFURL};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo,
};
use objc2_core_media::{CMTime, CMTimeRange};
use objc2_image_io::{
    kCGImagePropertyGIFDelayTime, kCGImagePropertyGIFDictionary, kCGImagePropertyGIFLoopCount,
    kCGImagePropertyGIFUnclampedDelayTime, CGImageDestination,
};

use crate::{gif_delta, image, CaptureError};

/// Timescale for the CMTimes we build (600 divides every common frame rate).
const TIMESCALE: i32 = 600;

/// What [`movie_info`] reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovieInfo {
    pub duration: f64,
    /// Pixel size of the first video track (display orientation).
    pub width: u32,
    pub height: u32,
}

pub(crate) fn asset_for(path: &Path) -> Result<objc2::rc::Retained<AVAsset>, CaptureError> {
    let url = crate::clipboard::file_url(path).ok_or_else(|| CaptureError::Framework("invalid movie path".into()))?;
    // SAFETY: opening a local file asset.
    Ok(unsafe { AVAsset::assetWithURL(&url) })
}

/// Duration and video size of `movie`. Blocks.
pub fn movie_info(movie: &Path) -> Result<MovieInfo, CaptureError> {
    let asset = asset_for(movie)?;
    // SAFETY: a valid static media type.
    let video =
        unsafe { AVMediaTypeVideo }.ok_or_else(|| CaptureError::Framework("AVMediaTypeVideo missing".into()))?;
    let track = crate::av_sync::tracks(&asset, video)?
        .into_iter()
        .next()
        .ok_or_else(|| CaptureError::Framework("the recording has no video".into()))?;
    // SAFETY: plain property reads once the tracks are loaded.
    #[allow(deprecated)] // `loadValuesAsynchronously…` for one number isn't worth a round-trip.
    let (duration, size) = unsafe { (asset.duration().seconds(), track.naturalSize()) };
    let duration = if duration.is_finite() { duration.max(0.0) } else { 0.0 };
    Ok(MovieInfo { duration, width: size.width.abs().round() as u32, height: size.height.abs().round() as u32 })
}

/// The frame of `movie` at `time` (seconds), at most `max_side` pixels on
/// its longer side, for the trim window's and the subtitle preview's
/// frames. Blocks.
pub fn frame_at(movie: &Path, time: f64, max_side: f64) -> Option<CFRetained<objc2_core_graphics::CGImage>> {
    let asset = asset_for(movie).ok()?;
    // SAFETY: plain setters on a fresh generator; a little tolerance keeps
    // scrubbing quick (it may snap to a nearby frame).
    let (generator, at) = unsafe {
        let g = AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset);
        g.setAppliesPreferredTrackTransform(true);
        g.setMaximumSize(CGSize::new(max_side, max_side));
        let tol = CMTime::with_seconds(0.05, TIMESCALE);
        g.setRequestedTimeToleranceBefore(tol);
        g.setRequestedTimeToleranceAfter(tol);
        (g, CMTime::with_seconds(time.max(0.0), TIMESCALE))
    };
    crate::av_sync::image_at(&generator, at).inspect_err(|e| log::warn!("preview frame at {time:.2} s: {e}")).ok()
}

fn time_range(range: TrimRange) -> CMTimeRange {
    // SAFETY: CMTime construction has no preconditions.
    unsafe {
        CMTimeRange {
            start: CMTime::with_seconds(range.start, TIMESCALE),
            duration: CMTime::with_seconds(range.len(), TIMESCALE),
        }
    }
}

/// Write `range` of `movie` to `dest` (must not exist), keeping the
/// container of `dest`'s extension (`.mp4` or `.mov`). Uses the passthrough
/// preset (no re-encode); falls back to re-encoding at the highest quality
/// when passthrough is not offered. Removes `dest` on failure or cancel.
pub fn export_trim(
    movie: &Path,
    dest: &Path,
    range: TrimRange,
    cancel: &AtomicBool,
    progress: &dyn Fn(f32),
) -> Result<(), CaptureError> {
    let asset = asset_for(movie)?;
    let url = crate::clipboard::file_url(dest).ok_or_else(|| CaptureError::Framework("invalid output path".into()))?;
    let mp4 = dest.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4") || e.eq_ignore_ascii_case("m4v"));
    // SAFETY: standard export session setup on a local asset; the preset
    // and file-type constants are valid statics.
    let session = unsafe {
        let file_type = if mp4 { AVFileTypeMPEG4 } else { AVFileTypeQuickTimeMovie }
            .ok_or_else(|| CaptureError::Framework("movie file type missing".into()))?;
        let session = AVAssetExportSession::exportSessionWithAsset_presetName(&asset, AVAssetExportPresetPassthrough)
            .or_else(|| {
                log::info!("trim: passthrough unavailable, re-encoding");
                AVAssetExportSession::exportSessionWithAsset_presetName(&asset, AVAssetExportPresetHighestQuality)
            })
            .ok_or_else(|| CaptureError::Framework("cannot export this recording".into()))?;
        session.setOutputURL(Some(&url));
        session.setOutputFileType(Some(file_type));
        session.setTimeRange(time_range(range));
        session
    };
    let result = crate::transcribe::run_export(&session, Some(cancel), Some(progress));
    if result.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    result
}

fn gif_err(dest: &Path, reason: &str) -> CaptureError {
    CaptureError::Write { path: dest.display().to_string(), reason: reason.to_string() }
}

/// Write `plan`'s frames of `movie` to `dest` as a GIF that loops forever.
/// Publish the complete file atomically. Cancellation and errors leave any
/// existing destination untouched.
pub fn export_gif(
    movie: &Path,
    dest: &Path,
    plan: &GifPlan,
    cancel: &AtomicBool,
    progress: &dyn Fn(f32),
) -> Result<(), CaptureError> {
    // Public plans can bypass the frame cap or truncate zip(). In particular,
    // a zero maximum size would also disable AVFoundation's downscaling.
    if !(1..=lumora_core::clip::MAX_GIF_FRAMES).contains(&plan.frames())
        || plan.frames() != plan.delays_cs.len()
        || plan.width == 0
        || plan.height == 0
        || plan.times.iter().any(|t| !t.is_finite() || *t < 0.0)
        || plan.delays_cs.iter().any(|&d| d == 0 || d > u16::MAX as u32)
    {
        return Err(CaptureError::Empty);
    }
    publish_gif(dest, cancel, progress, |tmp, file| write_gif(movie, tmp, file, dest, plan, cancel, progress))
}

fn publish_gif(
    dest: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(f32),
    encode: impl FnOnce(&Path, &mut File) -> Result<(), CaptureError>,
) -> Result<(), CaptureError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(CaptureError::Cancelled);
    }
    // Keep the original framework/cancellation error across the io::Result
    // boundary. ImageIO can take time to finalise after the last frame.
    let mut failure = None;
    lumora_core::lumora_doc::write_atomic_with(dest, |tmp, file| {
        if let Err(err) = encode(tmp, file) {
            failure = Some(err);
            return Err(std::io::ErrorKind::Other.into());
        }
        if cancel.load(Ordering::Relaxed) {
            failure = Some(CaptureError::Cancelled);
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        Ok(())
    })
    .map_err(|err| failure.unwrap_or_else(|| gif_err(dest, &err.to_string())))?;
    progress(1.0);
    Ok(())
}

fn write_gif(
    movie: &Path,
    tmp: &Path,
    file: &mut File,
    dest: &Path,
    plan: &GifPlan,
    cancel: &AtomicBool,
    progress: &dyn Fn(f32),
) -> Result<(), CaptureError> {
    let asset = asset_for(movie)?;
    // SAFETY: plain setters on a fresh generator for a local file. A
    // tolerance of half a frame lets AVFoundation decode fewer frames.
    let generator = unsafe {
        let g = AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset);
        g.setAppliesPreferredTrackTransform(true);
        g.setMaximumSize(CGSize::new(plan.width as f64, plan.height as f64));
        let fps = plan.frames() as f64 / plan.delays_cs.iter().map(|&d| d as f64 / 100.0).sum::<f64>().max(0.01);
        let tol = CMTime::with_seconds(0.5 / fps.max(1.0), TIMESCALE);
        g.setRequestedTimeToleranceBefore(tol);
        g.setRequestedTimeToleranceAfter(tol);
        g
    };
    let decode = |index: usize| {
        if cancel.load(Ordering::Relaxed) {
            return Err(CaptureError::Cancelled);
        }
        // SAFETY: CMTime construction has no preconditions.
        let time = unsafe { CMTime::with_seconds(plan.times[index], TIMESCALE) };
        let image = crate::av_sync::image_at(&generator, time)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(CaptureError::Cancelled);
        }
        Ok(image)
    };
    let mut reported = 0;
    let mut report = |count: usize| {
        if count > reported {
            reported = count;
            progress(0.9 * count as f32 / plan.frames() as f32);
        }
    };
    // Reuse both probe images if motion is too large for the cropped path.
    let mut probe = Vec::new();
    let encoded = gif_delta::encode(
        &plan.delays_cs,
        |i| {
            let image = decode(i)?;
            if i < 2 {
                probe.push(image.clone());
            } else if i == 2 {
                // The initial pair was accepted. Do not pin the decoder's
                // first surfaces for the rest of a long recording.
                probe.clear();
            }
            Ok(image)
        },
        |image| {
            let (w, h) = image::pixel_size(image);
            gif_delta::Rect::screen(w, h)?;
            image::bgra_pixels(image)
        },
        |image, area| {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            gif_still(image, area)
        },
        |i, block| {
            if cancel.load(Ordering::Relaxed) {
                return Err(CaptureError::Cancelled);
            }
            file.write_all(block).map_err(|e| gif_err(dest, &e.to_string()))?;
            report(i + 1);
            Ok(())
        },
    )?;
    if encoded {
        return Ok(());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(CaptureError::Cancelled);
    }
    // A later unsupported still may have left partial blocks in the private
    // file. ImageIO opens its own URL at offset zero.
    file.set_len(0).map_err(|e| gif_err(dest, &e.to_string()))?;
    let mut probe = probe.into_iter();
    let url = CFURL::from_file_path(tmp).ok_or_else(|| gif_err(dest, "invalid path"))?;
    let gif = CFString::from_static_str("com.compuserve.gif");
    // SAFETY: valid URL and UTI; options may be NULL.
    let destination = unsafe { CGImageDestination::with_url(&url, &gif, plan.frames(), None) }
        .ok_or_else(|| gif_err(dest, "cannot create file"))?;
    // Loop forever.
    let zero = CFNumber::new_i32(0);
    // SAFETY: ImageIO property keys are valid static CFStrings.
    let (gif_key, loop_key, delay_key, unclamped_key) = unsafe {
        (
            kCGImagePropertyGIFDictionary,
            kCGImagePropertyGIFLoopCount,
            kCGImagePropertyGIFDelayTime,
            kCGImagePropertyGIFUnclampedDelayTime,
        )
    };
    let file_props = nested(gif_key, &CFDictionary::<CFString, CFType>::from_slices(&[loop_key], &[&*zero]));
    // SAFETY: a CFString-keyed dictionary as ImageIO expects.
    unsafe { destination.set_properties(Some(file_props.as_opaque())) };

    // A fixed frame rate needs only one or two distinct delays. Both
    // dictionaries are immutable and can be shared for the whole export.
    let mut properties = BTreeMap::new();
    for (i, &delay) in plan.delays_cs.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(CaptureError::Cancelled);
        }
        let image = match probe.next() {
            Some(image) => image,
            None => decode(i)?,
        };
        let props = properties.entry(delay).or_insert_with(|| {
            let seconds = CFNumber::new_f64(delay as f64 / 100.0);
            let frame =
                CFDictionary::<CFString, CFType>::from_slices(&[delay_key, unclamped_key], &[&*seconds, &*seconds]);
            nested(gif_key, &frame)
        });
        // SAFETY: valid image and CFString-keyed properties.
        unsafe { destination.add_image(&image, Some(props.as_opaque())) };
        // Frames are ~90 % of the work; finalising (encoding) the rest.
        report(i + 1);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(CaptureError::Cancelled);
    }
    // SAFETY: every frame was added; finalising writes the file.
    if unsafe { destination.finalize() } {
        Ok(())
    } else {
        Err(gif_err(dest, "encoding failed"))
    }
}

/// Drop the alpha channel before ImageIO compresses a still. Screen frames
/// that reach this path are already opaque, but a CGImage with an alpha
/// channel makes ImageIO write a transparent GIF index, which the delta
/// encoder then rejects.
fn opaque_still(image: &CGImage) -> Option<CFRetained<CGImage>> {
    let (w, h) = image::pixel_size(image);
    if w == 0 || h == 0 {
        return None;
    }
    let space = CGImage::color_space(Some(image)).or_else(|| {
        CGColorSpace::with_name(Some(unsafe { objc2_core_graphics::kCGColorSpaceSRGB }))
            .or_else(CGColorSpace::new_device_rgb)
    })?;
    let info = CGImageAlphaInfo::NoneSkipFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    // SAFETY: null data lets CG allocate; CG computes the row bytes.
    let ctx = unsafe { CGBitmapContextCreate(std::ptr::null_mut(), w, h, 8, 0, Some(&space), info) }?;
    let rect = crate::content::rect_to_cg(lumora_core::Rect::new(0.0, 0.0, w as f64, h as f64));
    CGContext::draw_image(Some(&ctx), rect, Some(image));
    CGBitmapContextCreateImage(Some(&ctx))
}

/// Let ImageIO choose the palette and compress this opaque region. A still
/// with an unsupported layout triggers the native animation fallback.
fn gif_still(image: &CGImage, area: gif_delta::Rect) -> Option<Vec<u8>> {
    let (w, h) = image::pixel_size(image);
    let cropped;
    let input = if (area.width, area.height) == (w, h) {
        image
    } else {
        let frame = lumora_core::Rect::new(0.0, 0.0, w as f64, h as f64);
        let region = lumora_core::Rect::new(area.x as f64, area.y as f64, area.width as f64, area.height as f64);
        cropped = image::crop(image, frame, region).ok()?;
        &cropped
    };
    let opaque = opaque_still(input)?;
    let data = CFMutableData::new(None, 0)?;
    let gif = CFString::from_static_str("com.compuserve.gif");
    // SAFETY: valid data and UTI. Exactly one image is added before finalising.
    let dest = unsafe { CGImageDestination::with_data(&data, &gif, 1, None) }?;
    unsafe { dest.add_image(&opaque, None) };
    if !unsafe { dest.finalize() } {
        return None;
    }
    drop(dest);
    Some(data.to_vec())
}

/// `{ key: inner }`.
fn nested(key: &CFString, inner: &CFDictionary<CFString, CFType>) -> CFRetained<CFDictionary<CFString, CFType>> {
    let value: &CFType = inner.as_ref();
    CFDictionary::<CFString, CFType>::from_slices(&[key], &[value])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::fs;

    #[test]
    fn gif_publishes_only_after_success_and_checks_cancel_after_encoding() {
        let dir = lumora_core::lumora_doc::temp_path_for(&std::env::temp_dir().join("gif-test"));
        fs::create_dir(&dir).unwrap();
        let dest = dir.join("out.gif");
        fs::write(&dest, b"old").unwrap();
        let cancel = AtomicBool::new(false);
        let completed = Cell::new(0);
        let progress = |f| {
            assert_eq!(f, 1.0);
            assert_eq!(fs::read(&dest).unwrap(), b"complete");
            completed.set(completed.get() + 1);
        };
        let failed = publish_gif(&dest, &cancel, &progress, |tmp, _| {
            fs::write(tmp, b"partial").unwrap();
            assert_eq!(fs::read(&dest).unwrap(), b"old");
            Err(CaptureError::Empty)
        });
        assert!(matches!(failed, Err(CaptureError::Empty)));
        let cancelled = publish_gif(&dest, &cancel, &progress, |tmp, _| {
            fs::write(tmp, b"cancelled").unwrap();
            cancel.store(true, Ordering::Relaxed);
            Ok(())
        });
        assert!(matches!(cancelled, Err(CaptureError::Cancelled)));
        assert_eq!(fs::read(&dest).unwrap(), b"old");
        assert_eq!(completed.get(), 0);

        cancel.store(false, Ordering::Relaxed);
        let encode = |tmp: &Path, _: &mut File| {
            fs::write(tmp, b"complete").unwrap();
            Ok(())
        };
        publish_gif(&dest, &cancel, &progress, encode).unwrap();
        fs::remove_file(&dest).unwrap();
        fs::create_dir(&dest).unwrap();
        assert!(matches!(publish_gif(&dest, &cancel, &progress, encode), Err(CaptureError::Write { .. })));
        assert_eq!(completed.get(), 1);
        fs::remove_dir(&dest).unwrap();
        fs::remove_dir(dir).unwrap(); // No abandoned temporary siblings.
    }

    #[test]
    fn gif_native_still_preserves_crop_coordinates_and_accepts_opaque_pixels() {
        // An asymmetric corner distinguishes the two possible row orders.
        let mut pixels = [255; 4 * 4 * 3];
        let before = image::from_bgra(4, 3, &pixels).unwrap();
        pixels[44..].copy_from_slice(&[0, 0, 0, 255]);
        let after = image::from_bgra(4, 3, &pixels).unwrap();
        let mut calls = 0;
        let accepted = gif_delta::encode(
            &[7, 6, 7],
            |i| Ok::<_, ()>(if i < 2 { &before } else { &after }),
            |img| image::bgra_pixels(img),
            |img, area| {
                calls += 1;
                let data = gif_still(img, area)?;
                if calls == 2 {
                    assert_eq!((area.x, area.y, area.width, area.height), (3, 2, 1, 1));
                    let dot = image::decode_image(&data).unwrap();
                    assert_eq!(image::bgra_pixels(&dot).unwrap().2, [0, 0, 0, 255]);
                }
                Some(data)
            },
            |_, _| Ok(()),
        );
        assert_eq!(accepted, Ok(true));
        assert_eq!(calls, 2);
    }

    #[test]
    fn malformed_gif_plans_fail_before_opening_a_movie() {
        let plan = GifPlan::new(TrimRange::full(1.0), 15, (640, 360));
        let reject = |plan: GifPlan| {
            let path = Path::new("");
            let result = export_gif(path, path, &plan, &AtomicBool::new(false), &|_| panic!("unexpected progress"));
            assert!(matches!(result, Err(CaptureError::Empty)));
        };
        let too_many = lumora_core::clip::MAX_GIF_FRAMES + 1;
        reject(GifPlan { times: vec![0.0; too_many], delays_cs: vec![5; too_many], ..plan.clone() });
        reject(GifPlan { delays_cs: vec![], ..plan.clone() });
        reject(GifPlan { width: 0, ..plan.clone() });
        reject(GifPlan { times: vec![f64::NAN; plan.frames()], ..plan.clone() });
        reject(GifPlan { delays_cs: vec![0; plan.frames()], ..plan });
    }
}
