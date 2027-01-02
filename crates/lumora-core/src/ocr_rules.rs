//! Local, ordered, literal corrections for plain-text OCR copies only.
use std::borrow::Cow;
use std::fs;
use std::io::{self, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "ocr-rules.json";
pub const MAX_RULES: usize = 64;
pub const MAX_FIELD_CHARS: usize = 256;
const MAX_FILE_BYTES: u64 = 256 * 1024;
// Bound every intermediate result, including a chain of expanding rules.
const MAX_TEXT_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub enabled: bool,
    pub find: String,
    pub replace: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Rules {
    rows: Vec<Rule>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    TooMany,
    Invalid(usize),
    Duplicate(usize, usize),
    Unreadable,
    Changed,
    Save,
    TooLarge,
}

/// The editor keeps unfinished rows in memory. Only a validated table can
/// be published or run. Indices in validation errors are one-based.
#[derive(Clone, Debug, Default)]
pub struct Draft(pub Vec<Rule>);

impl Draft {
    pub fn add(&mut self) -> Result<usize, Error> {
        if self.0.len() >= MAX_RULES {
            return Err(Error::TooMany);
        }
        self.0.push(Rule { enabled: true, find: String::new(), replace: String::new() });
        Ok(self.0.len() - 1)
    }

    pub fn remove(&mut self, row: usize) {
        if row < self.0.len() {
            self.0.remove(row);
        }
    }

    pub fn move_to(&mut self, row: usize, to: usize) {
        if row < self.0.len() && to < self.0.len() {
            let rule = self.0.remove(row);
            self.0.insert(to, rule);
        }
    }

    pub fn validate(&self) -> Result<Rules, Error> {
        if self.0.len() > MAX_RULES {
            return Err(Error::TooMany);
        }
        for (i, rule) in self.0.iter().enumerate() {
            if rule.find.trim().is_empty()
                || rule.find == rule.replace
                || [&rule.find, &rule.replace]
                    .iter()
                    .any(|s| s.chars().count() > MAX_FIELD_CHARS || s.chars().any(char::is_control))
            {
                return Err(Error::Invalid(i + 1));
            }
            if let Some(first) = self.0[..i].iter().position(|r| r.find == rule.find) {
                return Err(Error::Duplicate(first + 1, i + 1));
            }
        }
        Ok(Rules { rows: self.0.clone() })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Preview<'a> {
    pub text: Cow<'a, str>,
    pub replacements: usize,
    pub matched_rules: usize,
    pub changed_lines: usize,
}

impl Preview<'_> {
    pub fn can_apply(&self) -> bool {
        self.changed_lines != 0 && !self.text.trim().is_empty()
    }
}

/// Neither find nor replace can contain line breaks, so line numbers are
/// stable even when an entire line is erased.
pub fn differences<'a>(before: &'a str, after: &'a str) -> impl Iterator<Item = (usize, &'a str, &'a str)> {
    before.split('\n').zip(after.split('\n')).enumerate().filter_map(|(i, (a, b))| (a != b).then_some((i + 1, a, b)))
}

impl Rules {
    pub fn draft(&self) -> Draft {
        Draft(self.rows.clone())
    }

    pub fn active(&self) -> bool {
        self.rows.iter().any(|r| r.enabled)
    }

    pub fn load(path: &Path) -> Result<Self, Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Stored {
            rows: Vec<Rule>,
        }
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(_) => return Err(Error::Unreadable),
        };
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).map_err(|_| Error::Unreadable)?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(Error::Unreadable);
        }
        let stored: Stored = serde_json::from_slice(&bytes).map_err(|_| Error::Unreadable)?;
        Draft(stored.rows).validate().map_err(|_| Error::Unreadable)
    }

    pub fn save(&self, path: &Path, previous: &Self) -> Result<(), Error> {
        if Self::load(path)? != *previous {
            return Err(Error::Changed);
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(|_| Error::Save)?;
        crate::lumora_doc::write_atomic(path, &bytes).map_err(|_| Error::Save)
    }

    pub fn preview<'a>(&self, original: &'a str) -> Result<Preview<'a>, Error> {
        let mut text = Cow::Borrowed(original);
        let mut replacements = 0;
        let mut matched_rules = 0;
        for rule in self.rows.iter().filter(|r| r.enabled) {
            if text.len() > MAX_TEXT_BYTES {
                return Err(Error::TooLarge);
            }
            let count = text.matches(&rule.find).count();
            if count == 0 {
                continue;
            }
            // Check growth before allocating. Each pass sees the previous
            // result but never recursively scans its own replacements.
            let remaining = text.len() - count * rule.find.len();
            if rule.replace.len() > (MAX_TEXT_BYTES - remaining) / count {
                return Err(Error::TooLarge);
            }
            text = Cow::Owned(text.replace(&rule.find, &rule.replace));
            replacements += count;
            matched_rules += 1;
        }
        let changed_lines = if replacements == 0 { 0 } else { differences(original, &text).count() };
        Ok(Preview { text, replacements, matched_rules, changed_lines })
    }
}

#[cfg(test)]
mod tests;
