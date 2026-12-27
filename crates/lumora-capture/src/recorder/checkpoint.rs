//! Blocking media work for interrupted recordings. Run on a worker queue.
//! Pausing only seals one segment. Concatenate once, at the final stop.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use lumora_core::click_log::sidecar_path;
use lumora_core::filename::unique_path;
use lumora_core::i18n::{tr, Msg};
use lumora_core::recording::draft::{publish, Draft};
use lumora_core::settings::{Codec, Recording};
use objc2_av_foundation::{
    AVAssetExportPresetPassthrough, AVAssetExportSession, AVFileTypeMPEG4, AVMutableComposition,
};
use objc2_core_media::{CMTime, CMTimeRange};

use crate::clip::{asset_for, frame_at, movie_info};
use crate::CaptureError;

pub fn profile(s: &Recording) -> u8 {
    u8::from(s.codec == Codec::Hevc) | (u8::from(s.system_audio) << 1) | (u8::from(s.microphone) << 2)
}

fn invalid() -> CaptureError {
    CaptureError::Framework(tr(Msg::RecordingDraftInvalid).into())
}

fn write_error(path: &Path, reason: std::io::Error) -> CaptureError {
    CaptureError::Write { path: path.display().to_string(), reason: reason.to_string() }
}

pub struct Checkpoint {
    pub draft: Draft,
    pub size: (u32, u32),
    pub elapsed: f64,
    pub skipped_tail: bool,
}

pub fn open(dir: PathBuf) -> Result<Checkpoint, CaptureError> {
    let mut draft = Draft::open(dir).map_err(|_| invalid())?;
    let mut skipped_tail = false;
    if let Err(e) = draft.recover(|p| {
        movie_info(p).is_ok_and(|m| m.duration > 0.0 && m.width > 0 && m.height > 0)
            && frame_at(p, 0.0, 128.0).is_some()
    }) {
        if e.kind() != std::io::ErrorKind::InvalidData {
            return Err(write_error(draft.dir(), e));
        }
        draft.keep_rejected_tail().map_err(|_| invalid())?;
        skipped_tail = true;
    }
    let mut size = None;
    let mut elapsed = 0.0;
    for path in draft.paths() {
        let info = movie_info(&path).map_err(|_| invalid())?;
        if info.duration <= 0.0 || info.width == 0 || info.height == 0 {
            return Err(invalid());
        }
        let dims = (info.width, info.height);
        if *size.get_or_insert(dims) != dims {
            return Err(invalid());
        }
        elapsed += info.duration;
    }
    Ok(Checkpoint { draft, size: size.ok_or_else(invalid)?, elapsed, skipped_tail })
}

/// Preserve all audio tracks. Use the composition's rational insertion
/// times, never wall-clock pause lengths or rounded HUD values.
#[allow(deprecated)] // Synchronous asset duration and insertion support macOS 14.
fn join(draft: &Draft, output: &Path) -> Result<Vec<f64>, CaptureError> {
    let url = crate::clipboard::file_url(output).ok_or_else(invalid)?;
    let mut boundaries = vec![0.0];
    // SAFETY: local assets, nonempty ranges, a fresh mutable composition,
    // and an export URL owned by this attempt.
    let session = unsafe {
        let composition = AVMutableComposition::composition();
        let zero = CMTime::with_seconds(0.0, 600);
        let mut at = zero;
        for path in draft.paths() {
            let asset = asset_for(&path)?;
            let duration = asset.duration();
            if !duration.seconds().is_finite() || duration.seconds() <= 0.0 {
                return Err(invalid());
            }
            let range = CMTimeRange { start: zero, duration };
            composition
                .insertTimeRange_ofAsset_atTime_error(range, &asset, at)
                .map_err(|e| CaptureError::Framework(e.localizedDescription().to_string()))?;
            let next = composition.duration();
            if !next.seconds().is_finite() || next.seconds() <= at.seconds() {
                return Err(invalid());
            }
            at = next;
            boundaries.push(at.seconds());
        }
        let session =
            AVAssetExportSession::exportSessionWithAsset_presetName(&composition, AVAssetExportPresetPassthrough)
                .ok_or_else(invalid)?;
        session.setOutputURL(Some(&url));
        session.setOutputFileType(Some(AVFileTypeMPEG4.ok_or_else(invalid)?));
        session
    };
    crate::transcribe::run_export(&session, None, None)?;
    let info = movie_info(output)?;
    if info.duration <= 0.0
        || (info.duration - boundaries[boundaries.len() - 1]).abs() > 0.1
        || frame_at(output, 0.0, 128.0).is_none()
    {
        return Err(invalid());
    }
    Ok(boundaries)
}

/// Publish only a completed movie. Failed joins and naming collisions
/// leave every checkpoint available to the recovery picker.
pub fn save(draft: Draft, elapsed: f64) -> Result<(PathBuf, f64), CaptureError> {
    let dest = draft.destination();
    let boundaries = match draft.paths().len() {
        0 => return Err(invalid()),
        1 => {
            let path = draft.paths().next().ok_or_else(invalid)?;
            publish(&path, &dest).map_err(|e| write_error(&dest, e))?;
            vec![0.0, elapsed]
        }
        _ => {
            let assembled = unique_path(draft.dir(), "export", "mp4", |p| p.symlink_metadata().is_ok());
            if assembled.symlink_metadata().is_ok() {
                return Err(invalid());
            }
            let result = join(&draft, &assembled).and_then(|times| {
                publish(&assembled, &dest).map_err(|e| write_error(&dest, e))?;
                Ok(times)
            });
            let _ = fs::remove_file(assembled);
            result?
        }
    };
    if let Some(log) = draft.event_log(&dest, &boundaries) {
        let result = File::create_new(sidecar_path(&dest)).and_then(|mut f| f.write_all(log.to_json().as_bytes()));
        if let Err(e) = result {
            log::warn!("could not publish recording events, keeping draft: {e}");
            return Ok((dest, boundaries[boundaries.len() - 1]));
        }
    }
    draft.clean();
    Ok((dest, boundaries[boundaries.len() - 1]))
}
