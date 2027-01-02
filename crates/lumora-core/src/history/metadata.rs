//! Read-only inspection of a checked PNG. The preview owns exactly the
//! bytes reviewed, independently of later edits to the file or selection.
use super::long_image::{self, Error, Staged, MAX_OUTPUT_PIXELS, MAX_SIDE};
use super::{classify, png_dimensions, FileClass, HistorySearch, ItemKind, SourceFile};
use std::io::{self, Write};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    path: PathBuf,
    file: SourceFile,
    created: u64,
    app: String,
    window: String,
}

impl HistorySearch {
    pub fn checked_metadata(&self) -> Option<Selection> {
        let mut rows = self.checked_items();
        let row = rows.next()?;
        if rows.next().is_some() || row.kind != ItemKind::Screenshot || classify(&row.path) != Some(FileClass::Image) {
            return None;
        }
        let file = row.file_identity?;
        let source = row.current_source(Some(file));
        Some(Selection {
            path: row.path.clone(),
            file,
            created: row.created_at,
            app: source.map(|s| s.app.clone()).unwrap_or_default(),
            window: source.map(|s| s.window_title.clone()).unwrap_or_default(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Strip,
    Keep,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Embedded {
    pub text: usize,
    pub exif: usize,
    /// Horizontal and vertical pixels per unit, with the PNG unit flag.
    pub resolution: Option<(u32, u32, bool)>,
    pub color: usize,
    pub other: usize,
}

pub struct Preview {
    selection: Selection,
    original: Vec<u8>,
    stripped_len: usize,
    dimensions: (u32, u32),
    embedded: Embedded,
}

impl Selection {
    pub fn inspect(self, validate: impl FnOnce(&[u8]) -> bool) -> Result<Preview, Error> {
        let original = long_image::read_png(&self.path, self.file)?;
        let dimensions = png_dimensions(&original).ok_or(Error::Decode)?;
        let (w, h) = (dimensions.0 as usize, dimensions.1 as usize);
        if w > MAX_SIDE || h > MAX_SIDE || w > MAX_OUTPUT_PIXELS / h {
            return Err(Error::Size);
        }
        let (embedded, stripped_len) = filter_png(&original, io::sink())?;
        if !validate(&original) {
            return Err(Error::Decode);
        }
        if super::regular_file_identity(&self.path) != Some(self.file) {
            return Err(Error::Changed);
        }
        Ok(Preview { selection: self, original, stripped_len, dimensions, embedded })
    }
}

impl Preview {
    pub fn filename(&self) -> &str {
        self.selection.path.file_name().and_then(|s| s.to_str()).unwrap_or_default()
    }

    pub fn source(&self) -> (&str, &str) {
        (&self.selection.app, &self.selection.window)
    }

    pub fn captured(&self) -> u64 {
        self.selection.created
    }

    pub fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }

    pub fn embedded(&self) -> &Embedded {
        &self.embedded
    }

    pub fn bytes(&self, mode: Mode) -> usize {
        match mode {
            Mode::Keep => self.original.len(),
            Mode::Strip => self.stripped_len,
        }
    }

    pub fn stage(self, path: PathBuf, mode: Mode) -> Result<Staged, Error> {
        let source = long_image::Selection(vec![(self.selection.path, self.selection.file)]);
        source.stage_png(path, self.dimensions, |file| match mode {
            Mode::Keep => file.write_all(&self.original),
            Mode::Strip => {
                let mut writer = io::BufWriter::new(file);
                filter_png(&self.original, &mut writer).map_err(|_| io::Error::other("PNG export failed"))?;
                writer.flush()
            }
        })
    }
}

/// Both passes use the same allowlist. Keep the original compressed samples,
/// palette if indexed, and transparency. No text or EXIF payload is expanded
/// or interpreted. Reject animation rather than quietly dropping frames.
fn filter_png(bytes: &[u8], mut output: impl Write) -> Result<(Embedded, usize), Error> {
    let mut info = Embedded::default();
    let indexed = bytes.get(25) == Some(&3);
    let (signature, mut rest) = bytes.split_at_checked(8).ok_or(Error::Decode)?;
    output.write_all(signature).map_err(|_| Error::Write)?;
    let mut size = signature.len();
    loop {
        let length = u32::from_be_bytes(rest.get(..4).ok_or(Error::Decode)?.try_into().unwrap()) as usize;
        let end = length.checked_add(12).ok_or(Error::Decode)?;
        let (chunk, tail) = rest.split_at_checked(end).ok_or(Error::Decode)?;
        rest = tail;
        let name = &chunk[4..8];
        match name {
            b"IHDR" | b"IDAT" | b"IEND" | b"tRNS" => (),
            b"PLTE" if indexed => (),
            b"acTL" | b"fcTL" | b"fdAT" => return Err(Error::Decode),
            _ => {
                match name {
                    b"tEXt" | b"zTXt" | b"iTXt" => info.text += 1,
                    b"eXIf" => info.exif += 1,
                    b"pHYs" if length == 9 && chunk[16] <= 1 => {
                        let x = u32::from_be_bytes(chunk[8..12].try_into().unwrap());
                        let y = u32::from_be_bytes(chunk[12..16].try_into().unwrap());
                        info.resolution = Some((x, y, chunk[16] == 1));
                    }
                    b"iCCP" | b"sRGB" | b"gAMA" | b"cHRM" | b"cICP" | b"PLTE" => info.color += 1,
                    _ if name[0].is_ascii_lowercase() => info.other += 1,
                    _ => return Err(Error::Decode),
                }
                continue;
            }
        }
        output.write_all(chunk).map_err(|_| Error::Write)?;
        size += chunk.len();
        if name == b"IEND" {
            return if rest.is_empty() && length == 0 { Ok((info, size)) } else { Err(Error::Decode) };
        }
    }
}
