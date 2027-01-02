//! Review an immutable checked selection, then publish independent PNG copies.
//! Keep one rasterized text stamp, a small sample and the source identities.
//! Decode one source at a time and recheck it at publication.
use super::long_image::{self, Error, Frame, Staged};
use super::{classify, FileClass, HistorySearch, ItemKind, SourceFile};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

pub use long_image::MAX_IMAGES;
pub const MAX_TEXT: usize = 120;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Source {
    path: PathBuf,
    identity: Result<SourceFile, Failure>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection(Vec<Source>);

impl HistorySearch {
    pub fn checked_watermark(&self) -> Option<Selection> {
        let mut sources = Vec::new();
        for item in self.checked_items() {
            if sources.len() == MAX_IMAGES {
                return None;
            }
            let identity = if item.kind != ItemKind::Screenshot || classify(&item.path) != Some(FileClass::Image) {
                Err(Failure::Unsupported)
            } else {
                item.file_identity.ok_or(Failure::File(Error::Changed))
            };
            sources.push(Source { path: item.path.clone(), identity });
        }
        (!sources.is_empty()).then_some(Selection(sources))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Unsupported,
    DoesNotFit,
    File(Error),
}

impl From<Error> for Failure {
    fn from(value: Error) -> Self {
        Self::File(value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Ready { x: usize, y: usize },
    Saved(PathBuf),
    Failed(Failure),
}

pub struct Row {
    source: Source,
    pub status: Status,
}

impl Row {
    pub fn path(&self) -> &Path {
        &self.source.path
    }
}

#[derive(Debug, Clone)]
pub struct Draft {
    pub text: String,
    /// Row-major, from top left (0) to bottom right (8).
    pub position: usize,
    pub opacity: String,
    pub font: String,
    pub margin: String,
}

impl Default for Draft {
    fn default() -> Self {
        Self { text: String::new(), position: 8, opacity: "65".into(), font: "32".into(), margin: "24".into() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invalid {
    Text,
    Position,
    Opacity,
    Font,
    Margin,
    Raster,
}

pub struct Stamp {
    position: usize,
    margin: usize,
    width: usize,
    height: usize,
    bgra: Vec<u8>,
}

impl Draft {
    /// The platform draws a single premultiplied BGRA line at native pixel size.
    /// Crop transparent font padding so margins refer to the visible ink.
    pub fn rasterize(
        &self,
        draw: impl FnOnce(&str, usize) -> Option<(usize, usize, Vec<u8>)>,
    ) -> Result<Stamp, Invalid> {
        let text = self.text.trim();
        // Unicode line and paragraph separators aren't control characters.
        // Check the original input because trim removes either at the edges.
        if text.is_empty()
            || text.chars().count() > MAX_TEXT
            || self.text.contains(char::is_control)
            || self.text.contains(['\u{2028}', '\u{2029}'])
        {
            return Err(Invalid::Text);
        }
        if self.position > 8 {
            return Err(Invalid::Position);
        }
        let number = |raw: &str, range: std::ops::RangeInclusive<usize>| {
            raw.trim().parse::<usize>().ok().filter(|n| range.contains(n))
        };
        let opacity = number(&self.opacity, 1..=100).ok_or(Invalid::Opacity)?;
        let font = number(&self.font, 6..=256).ok_or(Invalid::Font)?;
        let margin = number(&self.margin, 0..=4096).ok_or(Invalid::Margin)?;
        let (w, h, mut pixels) = draw(text, font).ok_or(Invalid::Raster)?;
        if w == 0 || h == 0 || w > 8192 || h > 512 || pixels.len() != w * h * 4 {
            return Err(Invalid::Raster);
        }
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
        for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
            for channel in &mut *p {
                *channel = ((*channel as usize * opacity + 50) / 100) as u8;
            }
            if p[3] != 0 {
                left = left.min(i % w);
                top = top.min(i / w);
                right = right.max(i % w + 1);
                bottom = bottom.max(i / w + 1);
            }
        }
        if right == 0 {
            return Err(Invalid::Raster);
        }
        let (width, height) = (right - left, bottom - top);
        let mut bgra = Vec::with_capacity(width * height * 4);
        for y in top..bottom {
            bgra.extend_from_slice(&pixels[(y * w + left) * 4..(y * w + right) * 4]);
        }
        Ok(Stamp { position: self.position, margin, width, height, bgra })
    }
}

impl Stamp {
    fn origin(&self, image: &Frame) -> Result<(usize, usize), Failure> {
        let axis = |length: usize, ink, alignment| {
            let space = length.checked_sub(ink).ok_or(Failure::DoesNotFit)?;
            match alignment {
                1 => Ok(space / 2),
                0 if space >= self.margin => Ok(self.margin),
                2 if space >= self.margin => Ok(space - self.margin),
                _ => Err(Failure::DoesNotFit),
            }
        };
        Ok((axis(image.width, self.width, self.position % 3)?, axis(image.height, self.height, self.position / 3)?))
    }

    fn paint(&self, frame: &mut Frame, x: usize, y: usize) {
        for (dy, row) in self.bgra.chunks_exact(self.width * 4).enumerate() {
            let start = ((y + dy) * frame.width + x) * 4;
            let dest = &mut frame.bgra[start..start + row.len()];
            for (src, dst) in row.chunks_exact(4).zip(dest.chunks_exact_mut(4)) {
                let inverse = 255 - u16::from(src[3]);
                for c in 0..4 {
                    dst[c] = src[c].saturating_add(((u16::from(dst[c]) * inverse + 127) / 255) as u8);
                }
            }
        }
    }
}

impl Source {
    fn load(
        &self,
        decode: impl FnMut(&[u8]) -> Option<(usize, usize, Vec<u8>)>,
    ) -> Result<(long_image::Selection, Frame), Failure> {
        let selection = long_image::Selection(vec![(self.path.clone(), self.identity?)]);
        let frame = selection.decode(decode)?.pop().ok_or(Error::Decode)?;
        Ok((selection, frame))
    }
}

pub struct Preview {
    stamp: Stamp,
    rows: Vec<Row>,
    sample: Option<(usize, usize, Vec<u8>)>,
}

impl Selection {
    pub fn prepare(&self, stamp: Stamp, mut decode: impl FnMut(&[u8]) -> Option<(usize, usize, Vec<u8>)>) -> Preview {
        let mut sample = None;
        let mut rows = Vec::with_capacity(self.0.len());
        for source in &self.0 {
            let result = source.load(&mut decode).and_then(|(_, mut image)| {
                let (x, y) = stamp.origin(&image)?;
                if sample.is_none() {
                    stamp.paint(&mut image, x, y);
                    sample = Some(thumbnail(&image));
                }
                Ok(Status::Ready { x, y })
            });
            rows.push(Row { source: source.clone(), status: result.unwrap_or_else(Status::Failed) });
        }
        Preview { stamp, rows, sample }
    }
}

fn thumbnail(frame: &Frame) -> (usize, usize, Vec<u8>) {
    let (w, h) = (frame.width, frame.height);
    let scale = (1120. / w as f64).min(520. / h as f64).min(1.);
    let width = ((w as f64 * scale).round() as usize).max(1);
    let height = ((h as f64 * scale).round() as usize).max(1);
    let mut pixels = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let line = frame.row((2 * y + 1) * h / (2 * height));
        for x in 0..width {
            let i = ((2 * x + 1) * w / (2 * width)) * 4;
            pixels.extend_from_slice(&line[i..i + 4]);
        }
    }
    (width, height, pixels)
}

impl Preview {
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn sample(&self) -> Option<(usize, usize, &[u8])> {
        self.sample.as_ref().map(|(w, h, p)| (*w, *h, p.as_slice()))
    }

    /// Only the rows that passed review are eligible. Staging and encoding
    /// run outside the caller's index lock. A failure affects one row only.
    pub fn publish(
        mut self,
        folder: &Path,
        mut decode: impl FnMut(&[u8]) -> Option<(usize, usize, Vec<u8>)>,
        mut encode: impl FnMut(&Composition, &mut File) -> io::Result<()>,
        mut commit: impl FnMut(Staged) -> Result<(), Error>,
    ) -> Vec<Row> {
        for row in &mut self.rows {
            let Status::Ready { x, y } = row.status else { continue };
            let mut publish_one = || -> Result<Status, Failure> {
                let (source, mut frame) = row.source.load(&mut decode)?;
                if self.stamp.origin(&frame)? != (x, y) {
                    return Err(Error::Changed.into());
                }
                self.stamp.paint(&mut frame, x, y);
                let path = destination(folder, row.path())?;
                let size = (frame.width as u32, frame.height as u32);
                let image = Composition(frame);
                let staged = source.stage_png(path.clone(), size, |file| encode(&image, file))?;
                commit(staged)?;
                Ok(Status::Saved(path))
            };
            row.status = publish_one().unwrap_or_else(Status::Failed);
        }
        self.rows
    }
}

fn destination(folder: &Path, source: &Path) -> Result<PathBuf, Error> {
    let stem = source.file_stem().ok_or(Error::Destination)?.to_string_lossy();
    let stem = stem.chars().take(52).collect::<String>();
    for n in 1..=999 {
        let path = folder.join(format!("{stem}-wm-{n}.png"));
        if !path.try_exists().map_err(|_| Error::Destination)?
            && !crate::lumora_doc::doc_path_for(&path).try_exists().map_err(|_| Error::Destination)?
        {
            return Ok(path);
        }
    }
    Err(Error::Destination)
}

pub struct Composition(Frame);

impl Composition {
    pub fn dimensions(&self) -> (u32, u32) {
        (self.0.width as u32, self.0.height as u32)
    }

    /// PNG stores straight RGBA. Keep the source alpha and avoid a second bitmap.
    pub fn write_rgba(&self, mut output: impl Write) -> io::Result<()> {
        let mut line = Vec::with_capacity(self.0.width * 4);
        for y in 0..self.0.height {
            line.clear();
            for p in self.0.row(y).chunks_exact(4) {
                let a = u16::from(p[3]);
                let straight = |c: u8| ((u16::from(c) * 255 + a / 2) / a.max(1)).min(255) as u8;
                line.extend_from_slice(&[straight(p[2]), straight(p[1]), straight(p[0]), p[3]]);
            }
            output.write_all(&line)?;
        }
        Ok(())
    }
}
