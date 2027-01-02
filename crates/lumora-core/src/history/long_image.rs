//! Vertical composition of checked PNGs. Keep only identities in the window
//! event. Decode once off main, then stream the reviewed rows into the encoder.
use super::{
    classify, png_dimensions, regular_file_identity as identity, FileClass, HistorySearch, ItemKind, SourceFile,
};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

mod publish;
pub use publish::Staged;
#[cfg(test)]
mod tests;

pub const MAX_IMAGES: usize = 64;
pub const MAX_GAP: usize = 4096;
const MAX_INPUT_BYTES: usize = 256 * 1024 * 1024;
pub(super) const MAX_OUTPUT_PIXELS: usize = 128 * 1024 * 1024;
pub(super) const MAX_SIDE: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Changed,
    Decode,
    Size,
    Crop,
    Destination,
    Write,
    Rollback,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection(pub(super) Vec<(PathBuf, SourceFile)>);

/// Only read the regular file observed by the index. Check its identity
/// at open and after the bounded read. The caller validates the PNG.
pub(super) fn read_png(path: &Path, id: SourceFile) -> Result<Vec<u8>, Error> {
    if identity(path) != Some(id) {
        return Err(Error::Changed);
    }
    if id.len > MAX_INPUT_BYTES as u64 {
        return Err(Error::Size);
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = opts.open(path).map_err(|_| Error::Changed)?;
    if file.metadata().ok().as_ref().and_then(SourceFile::from_metadata) != Some(id) {
        return Err(Error::Changed);
    }
    let mut bytes = Vec::with_capacity(id.len as usize);
    file.take(id.len + 1).read_to_end(&mut bytes).map_err(|_| Error::Decode)?;
    if bytes.len() as u64 != id.len || identity(path) != Some(id) {
        return Err(Error::Changed);
    }
    Ok(bytes)
}

impl HistorySearch {
    /// Reject mixed selections rather than silently losing checked rows.
    pub fn checked_long_image(&self) -> Option<Selection> {
        let mut sources = Vec::new();
        for item in self.checked_items() {
            if item.kind != ItemKind::Screenshot
                || classify(&item.path) != Some(FileClass::Image)
                || sources.len() == MAX_IMAGES
            {
                return None;
            }
            sources.push((item.path.clone(), item.file_identity?));
        }
        (sources.len() >= 2).then_some(Selection(sources))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub(super) gap: usize,
    pub(super) background: [u8; 3],
}

impl Layout {
    pub fn parse(gap: &str, color: &str) -> Option<Self> {
        let gap = gap.trim().parse::<usize>().ok()?;
        let color = color.trim().strip_prefix('#')?;
        if gap > MAX_GAP || color.len() != 6 || !color.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let [_, r, g, b] = u32::from_str_radix(color, 16).ok()?.to_be_bytes();
        Some(Self { gap, background: [r, g, b] })
    }
}

impl Selection {
    pub fn paths(&self) -> impl ExactSizeIterator<Item = &Path> {
        self.0.iter().map(|(path, _)| path.as_path())
    }

    /// Positions are zero-based in the current order.
    pub fn move_to(&mut self, from: usize, to: usize) -> bool {
        if from >= self.0.len() || to >= self.0.len() {
            return false;
        }
        let row = self.0.remove(from);
        self.0.insert(to, row);
        true
    }

    fn current(&self) -> bool {
        self.0.iter().all(|(path, id)| identity(path) == Some(*id))
    }

    pub fn prepare(
        self,
        layout: Layout,
        decode: impl FnMut(&[u8]) -> Option<(usize, usize, Vec<u8>)>,
    ) -> Result<Preview, Error> {
        let frames = self.decode(decode)?;
        let suggestions = std::iter::once(0).chain(frames.windows(2).map(|p| overlap(&p[0], &p[1]))).collect();
        Ok(Preview { selection: self, frames, suggestions, layout })
    }

    /// Shared with comparison sheets. Validate the opened file and bound
    /// decoded storage before passing any bytes to the platform decoder.
    pub(super) fn decode(
        &self,
        mut decode: impl FnMut(&[u8]) -> Option<(usize, usize, Vec<u8>)>,
    ) -> Result<Vec<Frame>, Error> {
        let mut remaining = MAX_INPUT_BYTES;
        let mut frames = Vec::with_capacity(self.0.len());
        for (path, id) in &self.0 {
            let bytes = read_png(path, *id)?;
            let (w, h) = png_dimensions(&bytes).ok_or(Error::Decode)?;
            let (width, height) = (w as usize, h as usize);
            if width == 0 || height == 0 || width.max(height) > MAX_SIDE {
                return Err(Error::Size);
            }
            let size = width.checked_mul(height).and_then(|n| n.checked_mul(4)).ok_or(Error::Size)?;
            remaining = remaining.checked_sub(size).ok_or(Error::Size)?;
            let (w, h, bgra) = decode(&bytes).ok_or(Error::Decode)?;
            if (w, h, bgra.len()) != (width, height, size) {
                return Err(Error::Decode);
            }
            frames.push(Frame { width, height, bgra });
        }
        Ok(frames)
    }
}

pub(super) struct Frame {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) bgra: Vec<u8>,
}

impl Frame {
    pub(super) fn row(&self, y: usize) -> &[u8] {
        &self.bgra[y * self.width * 4..(y + 1) * self.width * 4]
    }
}

/// Longest exact suffix/prefix match in linear row comparisons. Blank
/// margins alone are weak evidence. Never suggest deleting a whole image.
fn overlap(upper: &Frame, lower: &Frame) -> usize {
    if upper.width != lower.width {
        return 0;
    }
    let n = upper.height.min(lower.height);
    let mut prefix = vec![0; n];
    let advance = |mut count: usize, row: &[u8], prefix: &[usize]| {
        while count > 0 && lower.row(count) != row {
            count = prefix[count - 1];
        }
        count + usize::from(lower.row(count) == row)
    };
    for i in 1..n {
        prefix[i] = advance(prefix[i - 1], lower.row(i), &prefix);
    }
    let mut count = 0;
    for y in upper.height - n..upper.height {
        count = advance(count, upper.row(y), &prefix);
    }
    if count == lower.height || !(1..count).any(|i| lower.row(i) != lower.row(0)) {
        return 0;
    }
    count
}

pub struct Preview {
    selection: Selection,
    frames: Vec<Frame>,
    suggestions: Vec<usize>,
    layout: Layout,
}

impl Preview {
    /// Each row includes its original dimensions and a suggested top trim.
    pub fn rows(&self) -> impl ExactSizeIterator<Item = (&Path, usize, usize, usize)> {
        self.selection
            .paths()
            .zip(&self.frames)
            .zip(&self.suggestions)
            .map(|((path, f), &trim)| (path, f.width, f.height, trim))
    }

    pub fn dimensions(&self, trims: &[usize]) -> Result<(usize, usize), Error> {
        if trims.len() != self.frames.len() || trims[0] != 0 {
            return Err(Error::Crop);
        }
        let mut width = 0;
        let mut height = (trims.len() - 1) * self.layout.gap;
        for (frame, &trim) in self.frames.iter().zip(trims) {
            if trim >= frame.height {
                return Err(Error::Crop);
            }
            width = width.max(frame.width);
            height += frame.height - trim;
        }
        if height > MAX_SIDE || width > MAX_OUTPUT_PIXELS / height {
            return Err(Error::Size);
        }
        Ok((width, height))
    }

    pub fn compose(self, trims: Vec<usize>) -> Result<Composition, Error> {
        let size = self.dimensions(&trims)?;
        Ok(Composition { preview: self, trims, size })
    }
}

pub struct Composition {
    preview: Preview,
    trims: Vec<usize>,
    size: (usize, usize),
}

impl Composition {
    pub fn dimensions(&self) -> (u32, u32) {
        (self.size.0 as u32, self.size.1 as u32)
    }

    /// Center without resampling. Core Graphics gives premultiplied BGRA,
    /// so only the background contribution needs scaling by inverse alpha.
    pub fn write_rgb(&self, mut output: impl Write) -> io::Result<()> {
        let Layout { gap, background } = self.preview.layout;
        let blank = background.repeat(self.size.0);
        let mut line = blank.clone();
        for (i, (frame, &trim)) in self.preview.frames.iter().zip(&self.trims).enumerate() {
            if i != 0 {
                for _ in 0..gap {
                    output.write_all(&blank)?;
                }
            }
            line.copy_from_slice(&blank);
            let start = (self.size.0 - frame.width) / 2 * 3;
            for y in trim..frame.height {
                for (src, dst) in frame.row(y).chunks_exact(4).zip(line[start..].chunks_exact_mut(3)) {
                    let inverse = 255 - u16::from(src[3]);
                    for c in 0..3 {
                        let base = (u16::from(background[c]) * inverse + 127) / 255;
                        dst[c] = src[2 - c].saturating_add(base as u8);
                    }
                }
                output.write_all(&line)?;
            }
        }
        Ok(())
    }
}
