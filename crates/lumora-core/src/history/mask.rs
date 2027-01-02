//! On-device batch masking of saved screenshots. The review contains
//! pixel rectangles and category labels, never the recognized strings.
use super::{classify, png_dimensions, FileClass, HistorySearch, ItemKind, SourceFile};
use crate::i18n::Msg;
use crate::ocr::TextBox;
use crate::redact::{self, Category};
use crate::Rect;
use pattern::Pattern;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

mod pattern;
mod publish;
pub use publish::Staged;
#[cfg(test)]
mod tests;

pub const MAX_IMAGES: usize = 32;
const MAX_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Rules,
    Changed,
    Recognition,
    TooLarge,
    Write,
    Rollback,
}

pub struct Draft {
    pub phone: bool,
    pub email: bool,
    pub id: bool,
    pub keywords: String,
    pub pattern: String,
}

impl Default for Draft {
    fn default() -> Self {
        Self { phone: true, email: true, id: true, keywords: String::new(), pattern: String::new() }
    }
}

pub struct Rules {
    phone: bool,
    email: bool,
    id: bool,
    keywords: Vec<String>,
    pattern: Option<Pattern>,
}

impl Draft {
    pub fn validate(&self) -> Result<Rules, Error> {
        if self.keywords.chars().count() > 512 || self.keywords.chars().any(char::is_control) {
            return Err(Error::Rules);
        }
        let keywords: Vec<_> =
            self.keywords.split([',', '，']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase).collect();
        let pattern = (!self.pattern.is_empty()).then(|| Pattern::parse(&self.pattern)).transpose()?;
        if keywords.len() > 32 || !(self.phone || self.email || self.id || !keywords.is_empty() || pattern.is_some()) {
            return Err(Error::Rules);
        }
        Ok(Rules { phone: self.phone, email: self.email, id: self.id, keywords, pattern })
    }
}

/// OCR often misreads the check digit. Include 15-digit legacy shapes
/// and 17 digits plus a digit or X even when the checksum is invalid.
fn id_shape(value: &str) -> bool {
    value.split(|c: char| !(c.is_ascii_digit() || matches!(c, 'x' | 'X'))).any(|s| {
        let b = s.as_bytes();
        (b.len() == 15 && b.iter().all(u8::is_ascii_digit)) || (b.len() == 18 && b[..17].iter().all(u8::is_ascii_digit))
    })
}

fn normalize(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '！'..='～' => char::from_u32(ch as u32 - 0xfee0).unwrap(),
            '\u{3000}' => ' ',
            _ => ch,
        })
        .collect()
}

fn add(labels: &mut Vec<Msg>, key: Msg) {
    if !labels.contains(&key) {
        labels.push(key);
    }
}

impl Rules {
    fn builtins(&self, text: &str, labels: &mut Vec<Msg>) {
        if self.id && id_shape(text) {
            add(labels, Msg::RedactIdCard);
        }
        if self.phone || self.email {
            for hit in redact::detect(text, |c| match c {
                Category::Phone => self.phone,
                Category::Email => self.email,
                _ => false,
            }) {
                add(labels, if hit.category == Category::Email { Msg::RedactEmail } else { Msg::RedactPhone });
            }
        }
    }

    fn labels(&self, text: &str) -> Vec<Msg> {
        let mut labels = Vec::new();
        let normalized = normalize(text);
        self.builtins(&normalized, &mut labels);
        // Vision can split one identifier into runs, or put two independent
        // phone numbers next to one another on the same baseline.
        if normalized.contains(char::is_whitespace) {
            let parts: Vec<_> = normalized.split_whitespace().collect();
            for part in &parts {
                self.builtins(part, &mut labels);
            }
            let compact: String = normalized.chars().filter(|c| !c.is_whitespace()).collect();
            self.builtins(&compact, &mut labels);
            // Adjacent 3-4-4 mobiles form one overlong number run. Retry
            // whole groups only, never a substring of a longer identifier.
            if self.phone && !labels.contains(&Msg::RedactPhone) {
                for fields in parts.windows(3) {
                    if (fields[0].len(), fields[1].len(), fields[2].len()) == (3, 4, 4)
                        && fields.iter().all(|s| s.bytes().all(|b| b.is_ascii_digit()))
                    {
                        self.builtins(&fields.concat(), &mut labels);
                        if labels.contains(&Msg::RedactPhone) {
                            break;
                        }
                    }
                }
            }
        }
        if !self.keywords.is_empty() {
            let lower = text.to_lowercase();
            if self.keywords.iter().any(|k| lower.contains(k)) {
                add(&mut labels, Msg::HistoryMaskKeyword);
            }
        }
        if self.pattern.as_ref().is_some_and(|p| p.matches(text)) {
            add(&mut labels, Msg::HistoryMaskRegex);
        }
        labels
    }

    /// Cover complete contiguous OCR runs. Estimating glyph advances can
    /// leave the first or last digits of proportional text exposed.
    fn regions(&self, boxes: &[TextBox], w: usize, h: usize) -> Result<Vec<Region>, Error> {
        if boxes.len() > 4096 || boxes.iter().map(|b| b.text.len()).sum::<usize>() > 128 * 1024 {
            return Err(Error::TooLarge);
        }
        let canvas = Rect::new(0., 0., w as f64, h as f64);
        for b in boxes {
            let r = b.rect;
            if ![r.min_x(), r.max_x(), r.min_y(), r.max_y()].iter().all(|v| v.is_finite())
                || r.is_empty()
                || r.intersection(&canvas).is_none()
            {
                return Err(Error::Recognition);
            }
        }
        let mut regions = Vec::new();
        for line in redact::ocr_lines(boxes) {
            let chars: Vec<_> = line.text.chars().collect();
            let mut start = 0;
            for end in 1..=line.segments.len() {
                let prev = &line.segments[end - 1];
                if let Some(next) = line.segments.get(end) {
                    let gap = next.rect.min_x() - prev.rect.max_x();
                    if gap <= prev.rect.height().max(next.rect.height()) * 1.5 {
                        continue;
                    }
                }
                let group = &line.segments[start..end];
                let text: String = chars[group[0].chars.start..prev.chars.end].iter().collect();
                start = end;
                let labels = self.labels(&text);
                if labels.is_empty() {
                    continue;
                }
                let r = group.iter().fold(prev.rect, |a, b| a.union(&b.rect));
                let pad = (r.height() * redact::TEXT_PAD).ceil().max(1.);
                let region = Region {
                    left: (r.min_x() - pad).floor().max(0.) as usize,
                    top: (r.min_y() - pad).floor().max(0.) as usize,
                    right: ((r.max_x() + pad).ceil() as usize).min(w),
                    bottom: ((r.max_y() + pad).ceil() as usize).min(h),
                    labels,
                };
                if region.left >= region.right || region.top >= region.bottom {
                    return Err(Error::Recognition);
                }
                regions.push(region);
            }
        }
        Ok(regions)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Selection(Vec<(PathBuf, SourceFile)>);

impl std::fmt::Debug for Selection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MaskSelection").field("count", &self.0.len()).finish()
    }
}

impl HistorySearch {
    pub fn checked_mask(&self) -> Option<Selection> {
        let mut rows = Vec::new();
        for item in self.checked_items() {
            if item.archived
                || item.kind != ItemKind::Screenshot
                || classify(&item.path) != Some(FileClass::Image)
                || rows.len() == MAX_IMAGES
            {
                return None;
            }
            rows.push((item.path.clone(), item.file_identity?));
        }
        (!rows.is_empty()).then_some(Selection(rows))
    }
}

fn identity(path: &Path) -> Option<SourceFile> {
    SourceFile::from_metadata(&fs::symlink_metadata(path).ok()?)
}

pub struct Scan {
    pub width: usize,
    pub height: usize,
    pub bgra: Vec<u8>,
    pub boxes: Vec<TextBox>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Region {
    pub left: usize,
    pub top: usize,
    pub right: usize,
    pub bottom: usize,
    pub labels: Vec<Msg>,
}

pub struct Photo {
    path: PathBuf,
    id: SourceFile,
    width: usize,
    height: usize,
    pixels: Vec<u8>,
    regions: Vec<Region>,
}

pub struct Preview {
    photos: Vec<Photo>,
}

impl Selection {
    /// One bounded file at a time. Keep only matching pixels and geometry
    /// until confirmation. Never fall back to stale cached OCR text.
    pub fn preview(self, rules: &Rules, mut scan: impl FnMut(&[u8]) -> Option<Scan>) -> Result<Preview, Error> {
        let mut photos = Vec::new();
        let mut budget = MAX_BYTES;
        for (path, id) in self.0 {
            if id.len > MAX_BYTES as u64 {
                return Err(Error::TooLarge);
            }
            if identity(&path) != Some(id) {
                return Err(Error::Changed);
            }
            let mut options = fs::OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            }
            let file = options.open(&path).map_err(|_| Error::Changed)?;
            if file.metadata().ok().as_ref().and_then(SourceFile::from_metadata) != Some(id) {
                return Err(Error::Changed);
            }
            let mut bytes = Vec::with_capacity(id.len as usize);
            file.take(id.len + 1).read_to_end(&mut bytes).map_err(|_| Error::Recognition)?;
            if bytes.len() as u64 != id.len || identity(&path) != Some(id) {
                return Err(Error::Changed);
            }
            let (w, h) = png_dimensions(&bytes).ok_or(Error::Recognition)?;
            let size = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)).ok_or(Error::TooLarge)?;
            if size > budget || w.max(h) > 100_000 {
                return Err(Error::TooLarge);
            }
            let Scan { width, height, bgra, boxes } = scan(&bytes).ok_or(Error::Recognition)?;
            if (width, height, bgra.len()) != (w as usize, h as usize, size) {
                return Err(Error::Recognition);
            }
            let regions = rules.regions(&boxes, width, height)?;
            let pixels = if regions.is_empty() {
                Vec::new()
            } else {
                budget -= size;
                bgra
            };
            photos.push(Photo { path, id, width, height, pixels, regions });
        }
        Ok(Preview { photos })
    }
}

impl Preview {
    pub fn photos(&self) -> &[Photo] {
        &self.photos
    }

    pub fn matched(&self) -> usize {
        self.photos.iter().filter(|p| !p.regions.is_empty()).count()
    }
}

impl Photo {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn regions(&self) -> &[Region] {
        &self.regions
    }

    /// Project each hit outwards onto the thumbnail, so a thin mask
    /// remains visible even when the source is downsampled heavily.
    pub fn thumbnail(&self) -> Option<(usize, usize, Vec<u8>)> {
        if self.regions.is_empty() {
            return None;
        }
        let scale = (480.0 / self.width as f64).min(320.0 / self.height as f64).min(1.);
        let w = (self.width as f64 * scale).round().max(1.) as usize;
        let h = (self.height as f64 * scale).round().max(1.) as usize;
        let mut pixels = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let src = (y * self.height / h * self.width + x * self.width / w) * 4;
                pixels.extend_from_slice(&self.pixels[src..src + 4]);
            }
        }
        for r in &self.regions {
            let left = r.left * w / self.width;
            let right = (r.right * w).div_ceil(self.width);
            for y in r.top * h / self.height..(r.bottom * h).div_ceil(self.height) {
                for px in pixels[(y * w + left) * 4..(y * w + right) * 4].chunks_exact_mut(4) {
                    px.copy_from_slice(&[45, 45, 235, 255]);
                }
            }
        }
        Some((w, h, pixels))
    }

    fn mask(&mut self) {
        for r in &self.regions {
            for y in r.top..r.bottom {
                let row = y * self.width;
                for px in self.pixels[(row + r.left) * 4..(row + r.right) * 4].chunks_exact_mut(4) {
                    px.copy_from_slice(&[0, 0, 0, 255]);
                }
            }
        }
    }
}
