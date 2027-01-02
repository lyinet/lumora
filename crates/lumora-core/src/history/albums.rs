//! Smart albums store only rules. Their membership follows the live history
//! snapshot, independently of the grid's temporary filters and page limit.

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{query::Query, HistoryItem};

pub const FILE_NAME: &str = "smart-albums.json";
pub const MAX_ALBUMS: usize = 64;
const MAX_BYTES: u64 = 512 * 1024;
const DAY: u64 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlbumError {
    Name,
    Duplicate,
    Empty,
    Field,
    Date,
    Reversed,
    Full,
    Conflict,
    Load,
    Save,
}

// Keep user-supplied strings out of Debug output and UI events.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlbumDraft {
    pub name: String,
    pub keywords: String,
    pub tag: String,
    pub from: String,
    pub through: String,
}

/// Parse a Gregorian UTC calendar day once, including century leap rules.
fn midnight(date: &str) -> Result<u64, AlbumError> {
    if date.len() != 10
        || !date.bytes().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == b'-' } else { c.is_ascii_digit() })
    {
        return Err(AlbumError::Date);
    }
    let number = |s: &str| s.parse::<u64>().map_err(|_| AlbumError::Date);
    let (year, month, day) = (number(&date[..4])?, number(&date[5..7])?, number(&date[8..])?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let lengths = [31, 28 + u64::from(leap), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if year < 1970 || !(1..=12).contains(&month) || !(1..=lengths[month as usize - 1]).contains(&day) {
        return Err(AlbumError::Date);
    }
    let before = |y: u64| 365 * y + y / 4 - y / 100 + y / 400;
    let days = before(year - 1) - before(1969) + lengths[..month as usize - 1].iter().sum::<u64>() + day - 1;
    Ok(days * DAY)
}

#[derive(Clone, PartialEq, Eq)]
struct Rule {
    draft: AlbumDraft,
    terms: Query,
    start: u64,
    end: u64,
}

impl Rule {
    fn compile(mut draft: AlbumDraft) -> Result<Self, AlbumError> {
        for field in [&mut draft.name, &mut draft.keywords, &mut draft.tag, &mut draft.from, &mut draft.through] {
            *field = field.trim().to_owned();
            if field.chars().any(char::is_control) || field.chars().count() > 256 {
                return Err(AlbumError::Field);
            }
        }
        if draft.name.is_empty() || draft.name.chars().count() > 64 {
            return Err(AlbumError::Name);
        }
        if draft.keywords.is_empty() && draft.tag.is_empty() && draft.from.is_empty() && draft.through.is_empty() {
            return Err(AlbumError::Empty);
        }
        let start = if draft.from.is_empty() { 0 } else { midnight(&draft.from)? };
        let end = if draft.through.is_empty() { u64::MAX } else { midnight(&draft.through)? + DAY - 1 };
        if start > end {
            return Err(AlbumError::Reversed);
        }
        Ok(Self { terms: Query::parse(&draft.keywords), draft, start, end })
    }

    fn matches(&self, item: &HistoryItem) -> bool {
        (self.start..=self.end).contains(&item.created_at)
            && (self.draft.tag.is_empty() || item.tags.contains(&self.draft.tag))
            && (self.terms.is_empty() || self.terms.matches(item, true))
    }

    fn count(&self, items: &[HistoryItem], archive: bool) -> usize {
        items.iter().filter(|item| item.archived == archive && self.matches(item)).count()
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct SmartAlbums(Vec<Rule>);

impl SmartAlbums {
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &AlbumDraft> {
        self.0.iter().map(|rule| &rule.draft)
    }

    pub fn put(&mut self, index: Option<usize>, draft: AlbumDraft) -> Result<usize, AlbumError> {
        let rule = Rule::compile(draft)?;
        let name = rule.draft.name.to_lowercase();
        if self.entries().enumerate().any(|(i, d)| Some(i) != index && d.name.to_lowercase() == name) {
            return Err(AlbumError::Duplicate);
        }
        if let Some(i) = index {
            *self.0.get_mut(i).ok_or(AlbumError::Conflict)? = rule;
            return Ok(i);
        }
        if self.0.len() >= MAX_ALBUMS {
            return Err(AlbumError::Full);
        }
        self.0.push(rule);
        Ok(self.0.len() - 1)
    }

    pub fn remove(&mut self, index: usize) -> Result<(), AlbumError> {
        if index >= self.0.len() {
            return Err(AlbumError::Conflict);
        }
        self.0.remove(index);
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self, AlbumError> {
        // Only an absent directory entry means a fresh collection. Opening a
        // dangling symlink also returns NotFound, but renaming over it would
        // destroy the link. Reject special files before a potentially blocking read.
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() && meta.len() <= MAX_BYTES => {}
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            _ => return Err(AlbumError::Load),
        }
        let file = fs::File::open(path).map_err(|_| AlbumError::Load)?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|_| AlbumError::Load)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(AlbumError::Load);
        }
        let drafts: Vec<AlbumDraft> = serde_json::from_slice(&bytes).map_err(|_| AlbumError::Load)?;
        let mut book = Self::default();
        for draft in drafts {
            book.put(None, draft).map_err(|_| AlbumError::Load)?;
        }
        Ok(book)
    }

    /// Serialize cooperating macOS writers across the compare and rename.
    /// Lock a stable sibling since atomic replacement changes the data inode.
    pub fn save(&self, path: &Path, previous: &Self) -> Result<(), AlbumError> {
        #[cfg(unix)]
        let _lock = {
            use std::os::fd::AsRawFd;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|_| AlbumError::Save)?;
            }
            let file = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(path.with_extension("lock"))
                .map_err(|_| AlbumError::Save)?;
            // SAFETY: this descriptor stays open until the guard drops.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                return Err(if std::io::Error::last_os_error().kind() == ErrorKind::WouldBlock {
                    AlbumError::Conflict
                } else {
                    AlbumError::Save
                });
            }
            file
        };
        if Self::load(path)? != *previous {
            return Err(AlbumError::Conflict);
        }
        let bytes = serde_json::to_vec(&self.entries().collect::<Vec<_>>()).map_err(|_| AlbumError::Save)?;
        crate::lumora_doc::write_atomic(path, &bytes).map_err(|_| AlbumError::Save)
    }
}

#[derive(Default)]
pub(super) struct AlbumView {
    pub book: SmartAlbums,
    pub active: Option<usize>,
    pub counts: Vec<usize>,
}

impl AlbumView {
    pub fn recount(&mut self, items: &[HistoryItem], archive: bool) {
        self.counts = self.book.0.iter().map(|rule| rule.count(items, archive)).collect();
    }

    pub fn preview(draft: AlbumDraft, items: &[HistoryItem], archive: bool) -> Result<usize, AlbumError> {
        Ok(Rule::compile(draft)?.count(items, archive))
    }

    pub fn accepts(&self, item: &HistoryItem) -> bool {
        self.active.map_or(true, |i| self.book.0[i].matches(item))
    }

    pub fn patch_text(&mut self, before: &HistoryItem, after: &HistoryItem) {
        for (rule, count) in self.book.0.iter().zip(&mut self.counts) {
            if !rule.terms.is_empty() {
                *count = *count - usize::from(rule.matches(before)) + usize::from(rule.matches(after));
            }
        }
    }
}

#[cfg(test)]
mod tests;
