//! The picker always samples the full screenshot, even when its preview
//! fits in a few hundred points. Coordinates are top-left, zero-based.
use super::{classify, long_image, FileClass, HistoryItem, HistorySearch, ItemKind};
use crate::color::Rgb8;
use crate::i18n::Msg;
use std::path::PathBuf;

mod library;
pub use library::{Edit, Error, Library, Palette, FILE_NAME, MAX_COLORS, MAX_NAME, MAX_PALETTES};

#[cfg(test)]
mod tests;

impl HistorySearch {
    pub fn checked_color_source(&self) -> Option<PathBuf> {
        let mut selected = self.checked_items();
        let item = selected.next()?;
        (selected.next().is_none() && is_png(item)).then(|| item.path.clone())
    }
}

fn is_png(item: &HistoryItem) -> bool {
    item.kind == ItemKind::Screenshot && classify(&item.path) == Some(FileClass::Image)
}

pub struct Screenshot {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Screenshot {
    pub fn load(item: &HistoryItem, decode: impl FnMut(&[u8]) -> Option<(usize, usize, Vec<u8>)>) -> Result<Self, Msg> {
        if !is_png(item) {
            return Err(Msg::HistoryPaletteSelect);
        }
        let id = item.file_identity.ok_or(Msg::HistoryPaletteChanged)?;
        let selection = long_image::Selection(vec![(item.path.clone(), id)]);
        let mut frames = selection.decode(decode).map_err(|e| match e {
            long_image::Error::Changed => Msg::HistoryPaletteChanged,
            long_image::Error::Size => Msg::HistoryPaletteSize,
            _ => Msg::HistoryLongDecode,
        })?;
        let frame = frames.pop().ok_or(Msg::HistoryLongDecode)?;
        let image = Self::opaque(frame.width, frame.height, frame.bgra);
        item.check_source().map_err(|_| Msg::HistoryPaletteChanged)?;
        Ok(image)
    }

    // Core Graphics supplies premultiplied BGRA. Flatten over white once,
    // so preview, magnifier, saved RGB and contrast all use the same matte.
    fn opaque(width: usize, height: usize, mut pixels: Vec<u8>) -> Self {
        for p in pixels.chunks_exact_mut(4) {
            let matte = 255 - p[3];
            if matte != 0 {
                for c in &mut p[..3] {
                    *c = c.saturating_add(matte);
                }
                p[3] = 255;
            }
        }
        Self { width, height, pixels }
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    pub fn pixel(&self, x: usize, y: usize) -> Option<Rgb8> {
        if x >= self.width || y >= self.height {
            return None;
        }
        Rgb8::from_pixel(&self.pixels[(y * self.width + x) * 4..], true)
    }

    /// Normalized coordinates in the image rectangle (no letterboxing).
    pub fn position(&self, u: f64, v: f64) -> Option<(usize, usize)> {
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return None;
        }
        Some(((u * self.width as f64) as usize, (v * self.height as f64) as usize))
    }

    pub fn preview(&self) -> (usize, usize, Vec<u8>) {
        let scale = (960.0 / self.width as f64).min(600.0 / self.height as f64).min(1.0);
        let w = ((self.width as f64 * scale).round() as usize).max(1);
        let h = ((self.height as f64 * scale).round() as usize).max(1);
        let mut pixels = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let sy = (2 * y + 1) * self.height / (2 * h);
            for x in 0..w {
                let sx = (2 * x + 1) * self.width / (2 * w);
                let i = 4 * (sy * self.width + sx);
                pixels.extend_from_slice(&self.pixels[i..i + 4]);
            }
        }
        (w, h, pixels)
    }

    /// Nine by nine source pixels with a two-tone border at the center.
    /// Do not shift the grid at an edge, so the picked pixel stays fixed.
    pub fn loupe(&self, x: usize, y: usize) -> (usize, usize, Vec<u8>) {
        const SIDE: usize = 108;
        let mut pixels = Vec::with_capacity(SIDE * SIDE * 4);
        for j in 0..SIDE {
            for i in 0..SIDE {
                let (col, row) = (i / 12, j / 12);
                let center = col == 4 && row == 4;
                let (dx, dy) = (i % 12, j % 12);
                let edge = dx.min(dy).min(11 - dx).min(11 - dy);
                let bgra = if center && edge < 2 {
                    if edge == 0 {
                        [0, 0, 0, 255]
                    } else {
                        [255; 4]
                    }
                } else if dx == 0 || dy == 0 {
                    [96, 96, 96, 255]
                } else {
                    let color = x
                        .checked_add_signed(col as isize - 4)
                        .zip(y.checked_add_signed(row as isize - 4))
                        .and_then(|(sx, sy)| self.pixel(sx, sy));
                    color.map_or([48, 48, 48, 255], |p| [p.b, p.g, p.r, 255])
                };
                pixels.extend_from_slice(&bgra);
            }
        }
        (SIDE, SIDE, pixels)
    }
}
