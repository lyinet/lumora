//! Comparison sheets. A small live preview samples the same rows that
//! are streamed to PNG. Keep native-resolution sources immutable across edits.
use super::long_image::{self, Error, Frame, Layout, Staged, MAX_OUTPUT_PIXELS, MAX_SIDE};
use super::{classify, FileClass, HistorySearch, ItemKind, SourceFile};
use crate::color::Rgb8;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(test)]
mod tests;

pub const MAX_IMAGES: usize = 9;
pub const MAX_TITLE: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection(Vec<(PathBuf, Option<SourceFile>)>);

impl HistorySearch {
    /// Keep entries with no identity so the user sees which files need attention.
    pub fn checked_collage(&self) -> Option<Selection> {
        let mut sources = Vec::new();
        for item in self.checked_items() {
            if item.kind != ItemKind::Screenshot
                || classify(&item.path) != Some(FileClass::Image)
                || sources.len() == MAX_IMAGES
            {
                return None;
            }
            sources.push((item.path.clone(), item.file_identity));
        }
        (sources.len() >= 2).then_some(Selection(sources))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    Missing,
    Replaced,
    Unverified,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Issue {
    pub index: usize,
    pub path: PathBuf,
    pub kind: IssueKind,
}

impl Selection {
    /// Run on the worker. Report every affected slot, even for two equal
    /// filenames from different folders, before opening the review panel.
    pub fn issues(&self) -> Vec<Issue> {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(index, (path, expected))| {
                let kind = match fs::symlink_metadata(path) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => IssueKind::Missing,
                    Err(_) => IssueKind::Unverified,
                    Ok(_) if expected.is_none() => IssueKind::Unverified,
                    Ok(meta) if SourceFile::from_metadata(&meta) != *expected => IssueKind::Replaced,
                    Ok(_) => return None,
                };
                Some(Issue { index, path: path.clone(), kind })
            })
            .collect()
    }

    pub fn prepare(&self, decode: impl FnMut(&[u8]) -> Option<(usize, usize, Vec<u8>)>) -> Result<Preview, Error> {
        let sources = self
            .0
            .iter()
            .map(|(p, id)| Ok((p.clone(), id.ok_or(Error::Changed)?)))
            .collect::<Result<Vec<_>, Error>>()?;
        let selection = long_image::Selection(sources);
        let frames = selection.decode(decode)?;
        if !self.issues().is_empty() {
            return Err(Error::Changed);
        }
        Ok(Preview { selection, frames: frames.into() })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Grid,
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Title {
    Hidden,
    FileName,
    Custom(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Title(usize),
    Size,
    Render,
}

fn filename(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().replace(char::is_control, " ")
}

impl Title {
    fn text(&self, path: &Path, index: usize) -> Result<Option<String>, Problem> {
        match self {
            Self::Hidden => Ok(None),
            Self::FileName => Ok(Some(filename(path))),
            Self::Custom(s) => {
                let text = s.trim();
                if text.is_empty()
                    || text.chars().count() > MAX_TITLE
                    || text.contains(char::is_control)
                    || text.contains(['\u{2028}', '\u{2029}'])
                {
                    return Err(Problem::Title(index));
                }
                Ok(Some(text.to_owned()))
            }
        }
    }
}

pub struct Preview {
    selection: long_image::Selection,
    frames: Arc<[Frame]>,
}

impl Preview {
    pub fn names(&self) -> impl ExactSizeIterator<Item = String> + '_ {
        self.selection.paths().map(filename)
    }

    /// Rasterize only the short, transparent caption strips on the UI thread.
    /// All cells share one header height so screenshot baselines stay aligned.
    pub fn compose(
        &self,
        mode: Mode,
        layout: Layout,
        titles: &[Title],
        mut draw: impl FnMut(&str, usize, usize, bool) -> Option<Vec<u8>>,
    ) -> Result<Composition, Problem> {
        let count = self.frames.len();
        if titles.len() != count {
            return Err(Problem::Title(count.min(titles.len())));
        }
        let labels = titles
            .iter()
            .zip(self.selection.paths())
            .enumerate()
            .map(|(i, (title, path))| title.text(path, i))
            .collect::<Result<Vec<_>, _>>()?;
        let columns = match mode {
            Mode::Grid if count <= 4 => 2,
            Mode::Grid => 3,
            Mode::Horizontal => count,
            Mode::Vertical => 1,
        };
        let rows = count.div_ceil(columns);
        let mut width = self.frames.iter().map(|f| f.width).max().ok_or(Problem::Size)?;
        let height = self.frames.iter().map(|f| f.height).max().ok_or(Problem::Size)?;
        let header = if labels.iter().any(Option::is_some) {
            width = width.max(192);
            (width / 24).clamp(36, 96)
        } else {
            0
        };
        let stride = (width + layout.gap, height + header + layout.gap);
        let size = (columns * stride.0 - layout.gap, rows * stride.1 - layout.gap);
        if size.0.max(size.1) > MAX_SIDE || size.0 > MAX_OUTPUT_PIXELS / size.1 {
            return Err(Problem::Size);
        }
        let [r, g, b] = layout.background;
        let dark = Rgb8::new(r, g, b).prefers_dark_text();
        let mut captions = Vec::with_capacity(count);
        for label in labels {
            let Some(label) = label else {
                captions.push(None);
                continue;
            };
            let w = width.min(4096);
            let bgra = draw(&label, w, header, dark).ok_or(Problem::Render)?;
            if bgra.len() != w * header * 4 {
                return Err(Problem::Render);
            }
            captions.push(Some(Frame { width: w, height: header, bgra }));
        }
        Ok(Composition {
            selection: self.selection.clone(),
            frames: self.frames.clone(),
            captions,
            layout,
            columns,
            stride,
            header,
            size,
        })
    }
}

pub struct Composition {
    selection: long_image::Selection,
    frames: Arc<[Frame]>,
    captions: Vec<Option<Frame>>,
    layout: Layout,
    columns: usize,
    stride: (usize, usize),
    header: usize,
    size: (usize, usize),
}

impl Composition {
    pub fn dimensions(&self) -> (u32, u32) {
        (self.size.0 as u32, self.size.1 as u32)
    }

    fn row(&self, y: usize, line: &mut [u8], blank: &[u8]) {
        line.copy_from_slice(blank);
        let offset = y % self.stride.1;
        let start = y / self.stride.1 * self.columns;
        let width = self.stride.0 - self.layout.gap;
        let height = self.stride.1 - self.header - self.layout.gap;
        for i in start..(start + self.columns).min(self.frames.len()) {
            let (frame, top) = if offset < self.header {
                let Some(caption) = &self.captions[i] else { continue };
                (caption, 0)
            } else {
                let frame = &self.frames[i];
                (frame, self.header + (height - frame.height) / 2)
            };
            if !(top..top + frame.height).contains(&offset) {
                continue;
            }
            let x = (i - start) * self.stride.0 + (width - frame.width) / 2;
            let src = frame.row(offset - top);
            for (p, dst) in src.chunks_exact(4).zip(line[3 * x..].chunks_exact_mut(3)) {
                let inverse = 255 - u16::from(p[3]);
                for c in 0..3 {
                    let base = (u16::from(self.layout.background[c]) * inverse + 127) / 255;
                    dst[c] = p[2 - c].saturating_add(base as u8);
                }
            }
        }
    }

    /// Pixel-center sampling. Never allocate a second full-resolution sheet.
    pub fn thumbnail(&self) -> (usize, usize, Vec<u8>) {
        let (w, h) = self.size;
        let scale = (1024.0 / w as f64).min(640.0 / h as f64).min(1.0);
        let width = ((w as f64 * scale).round() as usize).max(1);
        let height = ((h as f64 * scale).round() as usize).max(1);
        let blank = self.layout.background.repeat(w);
        let mut line = blank.clone();
        let mut pixels = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            self.row((2 * y + 1) * h / (2 * height), &mut line, &blank);
            for x in 0..width {
                let i = ((2 * x + 1) * w / (2 * width)) * 3;
                pixels.extend_from_slice(&[line[i + 2], line[i + 1], line[i], 255]);
            }
        }
        (width, height, pixels)
    }

    pub fn write_rgb(&self, mut output: impl Write) -> io::Result<()> {
        let blank = self.layout.background.repeat(self.size.0);
        let mut line = blank.clone();
        for y in 0..self.size.1 {
            self.row(y, &mut line, &blank);
            output.write_all(&line)?;
        }
        Ok(())
    }

    pub fn stage(
        self,
        path: PathBuf,
        encode: impl FnOnce(&Self, &mut File) -> io::Result<()>,
    ) -> Result<Staged, Error> {
        self.selection.stage_png(path, self.dimensions(), |file| encode(&self, file))
    }
}
