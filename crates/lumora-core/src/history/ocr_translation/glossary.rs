//! A single bilingual term list. Both columns must be unique so either
//! translation direction gives one unambiguous answer.
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;

pub const FILE_NAME: &str = "ocr-glossary.txt";
pub const MAX_TERMS: usize = 128;
pub const MAX_TERM_CHARS: usize = 96;
const MAX_BYTES: usize = 128 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Invalid(usize),
    Duplicate(usize),
    TooLarge,
    Read,
    Changed,
    Save,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Glossary {
    draft: String,
    pub(super) terms: Vec<(String, String)>,
}

impl Glossary {
    pub fn draft(&self) -> &str {
        &self.draft
    }

    pub fn parse(draft: String) -> Result<Self, Error> {
        if draft.len() > MAX_BYTES {
            return Err(Error::TooLarge);
        }
        let mut terms: Vec<(String, String)> = Vec::new();
        for (i, line) in draft.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            if terms.len() == MAX_TERMS {
                return Err(Error::TooLarge);
            }
            let (en, zh) = line.split_once('=').ok_or(Error::Invalid(i + 1))?;
            let (en, zh) = (en.trim(), zh.trim());
            if [en, zh].iter().any(|s| {
                s.is_empty()
                    || s.contains(['=', '\u{2028}', '\u{2029}'])
                    || s.chars().any(char::is_control)
                    || s.chars().count() > MAX_TERM_CHARS
            }) {
                return Err(Error::Invalid(i + 1));
            }
            if terms.iter().any(|(left, right)| left.eq_ignore_ascii_case(en) || right.eq_ignore_ascii_case(zh)) {
                return Err(Error::Duplicate(i + 1));
            }
            terms.push((en.to_owned(), zh.to_owned()));
        }
        Ok(Self { draft, terms })
    }

    pub fn load(path: &Path) -> Result<Self, Error> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(_) => return Err(Error::Read),
        };
        let mut draft = String::new();
        file.take(MAX_BYTES as u64 + 1).read_to_string(&mut draft).map_err(|_| Error::Read)?;
        Self::parse(draft)
    }

    /// Check the previous draft again before replacing it. A panel may
    /// have been left open while a different editor saved this file.
    pub fn save(&self, path: &Path, previous: &Self) -> Result<(), Error> {
        if &Self::load(path)? != previous {
            return Err(Error::Changed);
        }
        crate::lumora_doc::write_atomic(path, self.draft.as_bytes()).map_err(|_| Error::Save)
    }
}
