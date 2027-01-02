//! Local named palettes. Keep a copy of the last observed file so a panel
//! cannot overwrite an intervening edit or an unreadable newer format.
use crate::color::Rgb8;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "color-palettes.json";
pub const MAX_PALETTES: usize = 64;
pub const MAX_NAME: usize = 48;
pub const MAX_COLORS: usize = 64;
const MAX_BYTES: u64 = 128 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Name,
    DuplicateName,
    DuplicateColor,
    TooManyPalettes,
    TooManyColors,
    Selection,
    Read,
    Changed,
    Write,
}

pub enum Edit {
    Create(String, Rgb8),
    Rename(usize, String),
    Delete(usize),
    Add(usize, Rgb8),
    Replace(usize, usize, Rgb8),
    Remove(usize, usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    pub name: String,
    pub colors: Vec<Rgb8>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileData {
    version: u8,
    palettes: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    colors: Vec<String>,
}

fn validate(palettes: &[Palette]) -> Result<(), Error> {
    if palettes.len() > MAX_PALETTES {
        return Err(Error::TooManyPalettes);
    }
    for (i, p) in palettes.iter().enumerate() {
        if p.name.is_empty()
            || p.name.trim() != p.name
            || p.name.chars().count() > MAX_NAME
            || p.name.contains(char::is_control)
            || p.name.contains(['\u{2028}', '\u{2029}'])
        {
            return Err(Error::Name);
        }
        if palettes[..i].iter().any(|other| other.name.eq_ignore_ascii_case(&p.name)) {
            return Err(Error::DuplicateName);
        }
        if p.colors.len() > MAX_COLORS {
            return Err(Error::TooManyColors);
        }
        if p.colors.iter().enumerate().any(|(i, c)| p.colors[..i].contains(c)) {
            return Err(Error::DuplicateColor);
        }
    }
    Ok(())
}

fn read(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Ok(meta) if meta.is_file() && meta.len() <= MAX_BYTES => (),
        _ => return Err(Error::Read),
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|_| Error::Read)?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|_| Error::Read)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::Read);
    }
    Ok(Some(bytes))
}

pub struct Library {
    path: PathBuf,
    previous: Option<Vec<u8>>,
    palettes: Vec<Palette>,
}

impl Library {
    pub fn open(path: PathBuf) -> Result<Self, Error> {
        let previous = read(&path)?;
        let mut palettes = Vec::new();
        if let Some(bytes) = &previous {
            let data: FileData = serde_json::from_slice(bytes).map_err(|_| Error::Read)?;
            if data.version != 1 {
                return Err(Error::Read);
            }
            for entry in data.palettes {
                let mut colors = Vec::new();
                for value in entry.colors {
                    if value.len() != 7
                        || !value.starts_with('#')
                        || !value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
                    {
                        return Err(Error::Read);
                    }
                    colors.push(Rgb8::from_hex(&value).ok_or(Error::Read)?);
                }
                palettes.push(Palette { name: entry.name, colors });
            }
            validate(&palettes).map_err(|_| Error::Read)?;
        }
        Ok(Self { path, previous, palettes })
    }

    pub fn palettes(&self) -> &[Palette] {
        &self.palettes
    }

    /// Only publish a change to the picker after the atomic file write succeeds.
    pub fn apply(&mut self, edit: Edit) -> Result<(), Error> {
        let mut next = self.palettes.clone();
        match edit {
            Edit::Create(name, color) => next.push(Palette { name: name.trim().into(), colors: vec![color] }),
            Edit::Rename(i, name) => next.get_mut(i).ok_or(Error::Selection)?.name = name.trim().into(),
            Edit::Delete(i) => {
                if i >= next.len() {
                    return Err(Error::Selection);
                }
                next.remove(i);
            }
            Edit::Add(i, c) => next.get_mut(i).ok_or(Error::Selection)?.colors.push(c),
            Edit::Replace(i, j, c) => {
                let colors = &mut next.get_mut(i).ok_or(Error::Selection)?.colors;
                *colors.get_mut(j).ok_or(Error::Selection)? = c;
            }
            Edit::Remove(i, j) => {
                let colors = &mut next.get_mut(i).ok_or(Error::Selection)?.colors;
                if j >= colors.len() {
                    return Err(Error::Selection);
                }
                colors.remove(j);
            }
        }
        validate(&next)?;
        let data = FileData {
            version: 1,
            palettes: next
                .iter()
                .map(|p| Entry { name: p.name.clone(), colors: p.colors.iter().map(|c| c.hex()).collect() })
                .collect(),
        };
        let bytes = serde_json::to_vec(&data).map_err(|_| Error::Write)?;
        if read(&self.path)? != self.previous {
            return Err(Error::Changed);
        }
        crate::lumora_doc::write_atomic(&self.path, &bytes).map_err(|_| Error::Write)?;
        self.previous = Some(bytes);
        self.palettes = next;
        Ok(())
    }
}
