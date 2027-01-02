//! On-demand screenshot review. No content signatures or OCR leave the device.
//! Discovery and execution do file I/O and belong off the main thread.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hasher};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use super::{classify, FileClass, FileMeta, HistoryIndex, HistoryItem, ItemKind, SourceFile};
use crate::lumora_doc::doc_path_for;

mod cleanup;
mod recycle;
mod undo;
mod visual;
pub use cleanup::{find_cleanup, Evidence};
pub use recycle::{CleanupBatch, CleanupError};
pub use undo::{TrashMove, Undo};
pub use visual::{find_visual, PerceptualHash};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Files {
    image: SourceFile,
    document: Option<SourceFile>,
}

impl Files {
    fn read(item: &HistoryItem) -> Option<Self> {
        if item.kind != ItemKind::Screenshot || classify(&item.path) != Some(FileClass::Image) {
            return None;
        }
        // Do not follow a symlink or accept an unindexed/new sidecar.
        let image = SourceFile::from_metadata(&fs::symlink_metadata(&item.path).ok()?)?;
        if image.len == 0
            || (image.len, image.modified_seconds()) != (item.size_bytes, item.modified_at)
            || item.file_identity.is_some_and(|id| id != image)
        {
            return None;
        }
        let sibling = doc_path_for(&item.path);
        let document = match (item.document.as_ref(), fs::symlink_metadata(&sibling)) {
            (Some(path), Ok(meta)) if *path == sibling => Some(SourceFile::from_metadata(&meta)?),
            (None, Err(err)) if err.kind() == io::ErrorKind::NotFound => None,
            _ => return None,
        };
        Some(Self { image, document })
    }
}

// An in-place edit can preserve both the file number and the exact mtime.
// These checksums live only for this review. Exact grouping still compares bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Contents {
    image: u64,
    document: Option<u64>,
}

impl Contents {
    fn read(item: &HistoryItem, files: Files) -> Option<Self> {
        let image = checksum(&item.path, files.image)?;
        let document = match (&item.document, files.document) {
            (Some(path), Some(id)) => Some(checksum(path, id)?),
            (None, None) => None,
            _ => return None,
        };
        Some(Self { image, document })
    }
}

fn checksum(path: &Path, expected: SourceFile) -> Option<u64> {
    let identity = || SourceFile::from_metadata(&fs::symlink_metadata(path).ok()?);
    if identity()? != expected {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    if SourceFile::from_metadata(&file.metadata().ok()?)? != expected {
        return None;
    }
    let mut hash = DefaultHasher::new();
    let mut buf = [0; 8192];
    let mut remaining = expected.len;
    while remaining > 0 {
        let n = remaining.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n]).ok()?;
        hash.write(&buf[..n]);
        remaining -= n as u64;
    }
    (identity()? == expected).then(|| hash.finish())
}

// A second index row can own the same path (including an orphan document).
// Canonicalize names, not inodes: two distinct hard links can be reviewed.
fn owners(items: &[HistoryItem]) -> HashMap<PathBuf, usize> {
    let mut counts = HashMap::new();
    for row in items {
        for path in std::iter::once(&row.path).chain(&row.document) {
            if let Ok(name) = fs::canonicalize(path) {
                *counts.entry(name).or_default() += 1;
            }
        }
    }
    counts
}

fn unique(item: &HistoryItem, owners: &HashMap<PathBuf, usize>) -> bool {
    std::iter::once(&item.path)
        .chain(&item.document)
        .all(|p| fs::canonicalize(p).ok().and_then(|key| owners.get(&key)) == Some(&1))
}

/// A reviewed row together with the on-disk identities seen during discovery.
#[derive(Clone)]
pub struct Member {
    item: HistoryItem,
    files: Files,
    contents: Option<Contents>,
}

impl Member {
    pub fn item(&self) -> &HistoryItem {
        &self.item
    }

    pub fn protected(&self) -> bool {
        protected(&self.item)
    }

    fn contents_match(&self) -> bool {
        self.contents.is_some_and(|seen| Contents::read(&self.item, self.files) == Some(seen))
    }

    fn current(&self, index: &HistoryIndex, owners: &HashMap<PathBuf, usize>, deleting: bool) -> bool {
        let Some(now) = index.get(&self.item.path) else { return false };
        (!deleting
            || (!protected(now)
                && now.details == self.item.details
                && now.annotation_template == self.item.annotation_template))
            && !now.archived
            && now.created_at == self.item.created_at
            && unique(now, owners)
            && Files::read(now) == Some(self.files)
    }

    fn identical(&self, other: &Self) -> bool {
        // On non-Unix targets SourceFile contains only length and timestamp.
        #[cfg(unix)]
        if self.files.image == other.files.image {
            return true;
        }
        equal_bytes(&self.item.path, &other.item.path, self.item.size_bytes).unwrap_or(false)
    }
}

fn protected(item: &HistoryItem) -> bool {
    item.favorite || !item.tags.is_empty()
}

// Only compare equal-length candidates. A thumbnail key includes the path,
// so it cannot establish equality between independently saved copies.
pub(super) fn equal_bytes(a: &Path, b: &Path, mut remaining: u64) -> io::Result<bool> {
    let (mut a, mut b) = (fs::File::open(a)?, fs::File::open(b)?);
    let (mut left, mut right) = ([0; 8192], [0; 8192]);
    while remaining > 0 {
        let n = remaining.min(left.len() as u64) as usize;
        a.read_exact(&mut left[..n])?;
        b.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    Ok(true)
}

/// Distinct character trigrams work for unsegmented Chinese as well as English.
/// Ignore case and whitespace. Short or repetitive UI labels are weak evidence.
struct Text {
    dimensions: (u32, u32),
    grams: HashSet<[char; 3]>,
}

impl Text {
    fn of(item: &HistoryItem) -> Option<Self> {
        let dimensions = item.dimensions()?;
        if dimensions.0 == 0 || dimensions.1 == 0 {
            return None;
        }
        let grams = trigrams(item.ocr_text.as_ref()?);
        (grams.len() >= 12).then_some(Self { dimensions, grams })
    }

    fn similar(&self, other: &Self) -> bool {
        // Sørensen–Dice coefficient >= 0.90.
        self.dimensions == other.dimensions
            && 20 * self.grams.intersection(&other.grams).count() >= 9 * (self.grams.len() + other.grams.len())
    }
}

fn trigrams(text: &str) -> HashSet<[char; 3]> {
    let chars: Vec<_> = text.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
    chars.windows(3).map(|s| [s[0], s[1], s[2]]).collect()
}

/// Protected rows appear first in the review. Newest is independent of protection.
pub struct Group {
    members: Vec<Member>,
    similar: bool,
    visual_score: Option<u8>,
    evidence: Option<Evidence>,
}

impl Group {
    pub fn members(&self) -> &[Member] {
        &self.members
    }

    /// Fuzzy matches require the user to review the images.
    pub fn similar(&self) -> bool {
        self.similar
    }

    pub fn protected_count(&self) -> usize {
        self.members.iter().filter(|m| m.protected()).count()
    }

    /// Groups are nonempty. Break timestamp ties by the same path order as History.
    pub fn newest_index(&self) -> usize {
        self.members
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.item.cmp_newest_first(&b.item))
            .expect("a duplicate group has at least two members")
            .0
    }

    /// Lowest pairwise hash similarity, only for a visual review.
    pub fn visual_score(&self) -> Option<u8> {
        self.visual_score
    }

    pub fn cleanup_evidence(&self) -> Option<Evidence> {
        self.evidence
    }

    /// Largest PNG in bytes. Resolve ties by capture time, then path.
    pub fn largest_index(&self) -> usize {
        self.members
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                b.item.size_bytes.cmp(&a.item.size_bytes).then_with(|| a.item.cmp_newest_first(&b.item))
            })
            .unwrap()
            .0
    }

    /// The newest favorite if available, otherwise the newest screenshot.
    pub fn favorite_first_index(&self) -> usize {
        self.members
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                b.item.favorite.cmp(&a.item.favorite).then_with(|| a.item.cmp_newest_first(&b.item))
            })
            .unwrap()
            .0
    }

    fn size(&self) -> u64 {
        self.members[0].item.size_bytes
    }
}

/// One bucket per distinct PNG payload, including singletons. Audit needs
/// exact duplicates before the separate OCR similarity pass merges groups.
pub(super) fn exact_buckets(items: &[HistoryItem]) -> Vec<Group> {
    let counts = owners(items);
    let mut rows: Vec<_> = items
        .iter()
        .filter(|item| !item.archived)
        .filter_map(|item| {
            let files = Files::read(item)?;
            unique(item, &counts).then(|| Member { item: item.clone(), files, contents: None })
        })
        .collect();
    rows.sort_by(|a, b| b.item.size_bytes.cmp(&a.item.size_bytes).then_with(|| a.item.cmp_newest_first(&b.item)));

    // Hash only repeated sizes. Verify each hash match byte for byte, including
    // when OCR has finished for only one copy. Retain the discovery digest for
    // the later confirmation check, never replace it with a newer observation.
    let mut exact: Vec<Group> = Vec::new();
    let mut buckets: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut size = None;
    let mut rows = rows.into_iter().peekable();
    while let Some(mut row) = rows.next() {
        let len = row.item.size_bytes;
        if size != Some(len) {
            buckets.clear();
            size = Some(len);
            if !rows.peek().is_some_and(|next| next.item.size_bytes == len) {
                exact.push(Group { members: vec![row], similar: false, visual_score: None, evidence: None });
                continue;
            }
        }
        let Some(contents) = Contents::read(&row.item, row.files) else { continue };
        row.contents = Some(contents);
        let bucket = buckets.entry(contents.image).or_default();
        if let Some(&i) = bucket.iter().find(|&&i| row.identical(&exact[i].members[0])) {
            exact[i].members.push(row);
            continue;
        }
        bucket.push(exact.len());
        exact.push(Group { members: vec![row], similar: false, visual_score: None, evidence: None });
    }

    exact
}

/// Discover groups over the entire index, independent of filters and paging.
pub fn find(items: &[HistoryItem]) -> Vec<Group> {
    let exact = exact_buckets(items);
    // Compare against every distinct content in a group. A≈B and B≈C must
    // never be enough to delete C when A is chosen as the keeper.
    let mut groups: Vec<(Group, Vec<Text>)> = Vec::new();
    for group in exact {
        let Some(text) = group.members.iter().find_map(|m| Text::of(&m.item)) else {
            if group.members.len() > 1 {
                groups.push((group, Vec::new()));
            }
            continue;
        };
        let mut near = groups.iter_mut().rev().take_while(|(g, _)| g.size() - group.size() <= g.size() / 20);
        if let Some((matched, texts)) = near.find(|(_, ts)| !ts.is_empty() && ts.iter().all(|t| text.similar(t))) {
            matched.similar = true;
            matched.members.extend(group.members);
            texts.push(text);
        } else {
            groups.push((group, vec![text]));
        }
    }
    let mut result: Vec<_> = groups
        .into_iter()
        .filter(|(g, _)| g.members.len() > 1)
        .map(|(mut g, _)| {
            // Unique sizes only need checksums if they made a similar group.
            g.members.retain_mut(|m| {
                if m.contents.is_none() {
                    m.contents = Contents::read(&m.item, m.files);
                }
                m.contents.is_some()
            });
            g.members.sort_by(|a, b| b.protected().cmp(&a.protected()).then_with(|| a.item.cmp_newest_first(&b.item)));
            g
        })
        .filter(|g| g.members.len() > 1)
        .collect();
    result.sort_by_key(|g| Reverse(g.members.iter().map(|m| m.item.created_at).max()));
    result
}

/// Only explicitly reviewed groups with at least one eligible target are queued.
#[derive(Default)]
pub struct Plan {
    groups: Vec<(Member, Vec<Member>)>,
    protected: usize,
}

impl Plan {
    pub fn keep(&mut self, group: Group, index: usize) {
        let all = vec![true; group.members.len()];
        self.keep_checked(group, index, &all);
    }

    /// Checkboxes mark removal candidates in the original display order.
    /// The keeper and protected rows always win over a checkbox.
    pub fn keep_checked(&mut self, mut group: Group, index: usize, checked: &[bool]) {
        if index >= group.members.len() || checked.len() != group.members.len() {
            return;
        }
        let protected = group.protected_count();
        let keeper = group.members.remove(index);
        let mut flags = checked[..index].iter().chain(&checked[index + 1..]);
        group.members.retain(|m| flags.next() == Some(&true) && !m.protected());
        if !group.members.is_empty() {
            self.protected += protected;
            self.groups.push((keeper, group.members));
        }
    }

    pub fn group_count(&self) -> usize {
        self.groups.len()
    }

    pub fn protected_count(&self) -> usize {
        self.protected
    }

    pub fn targets(&self) -> impl Iterator<Item = &HistoryItem> {
        self.groups.iter().flat_map(|(_, rows)| rows.iter().map(Member::item))
    }

    /// Call only after confirmation, under the history index lock. A changed
    /// keeper blocks its own group, a changed target only its own move.
    pub fn apply(self, index: &mut HistoryIndex, mut trash: impl FnMut(&Path) -> bool) -> Report {
        let counts = owners(&index.items);
        let mut moved = Vec::new();
        let mut partial = Vec::new();
        let mut failures = Vec::new();
        for (keeper, targets) in self.groups {
            for target in targets {
                // Reading a large editable document can take time. Check both
                // paths again after the reads, immediately before the move.
                if !keeper.contents_match()
                    || !target.contents_match()
                    || !keeper.current(index, &counts, false)
                    || !target.current(index, &counts, true)
                {
                    failures.push(Failure::Changed(target.item.path));
                } else if !trash(&target.item.path) {
                    failures.push(Failure::Trash(target.item.path));
                } else {
                    if let Some(doc) = target.item.document.as_ref() {
                        // The system may run other work while trashing the PNG.
                        let current = target.files.document.and_then(|id| checksum(doc, id));
                        let unchanged = current.is_some() && current == target.contents.and_then(|c| c.document);
                        if !unchanged || !trash(doc) {
                            failures.push(Failure::Document(doc.clone()));
                            partial.push((target, unchanged));
                            continue;
                        }
                    }
                    moved.push(target.item.path);
                }
            }
        }
        index.remove_many(&moved);
        // The PNG is already in Trash even if its sibling could not be moved.
        // Reindex a surviving regular document immediately, without rebinding
        // the old PNG's OCR or attaching its note to a replacement document.
        for (target, unchanged) in partial {
            index.remove(&target.item.path);
            let doc = target.item.document.as_ref().unwrap();
            let Some(meta) = fs::symlink_metadata(doc).ok().and_then(|m| FileMeta::from_metadata(&m)) else {
                continue;
            };
            let mut orphan = HistoryItem::new(doc.clone(), ItemKind::Document, meta);
            if unchanged
                && orphan.file_identity == target.files.document
                && target.files.document.and_then(|id| checksum(doc, id)) == target.contents.and_then(|c| c.document)
            {
                orphan.inherit_from_counterpart(&target.item);
            }
            index.upsert(orphan);
        }
        Report { moved: moved.len(), failures }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Changed(PathBuf),
    Trash(PathBuf),
    /// The PNG was moved, but the editable sibling remains.
    Document(PathBuf),
}

#[derive(Debug)]
pub struct Report {
    pub moved: usize,
    pub failures: Vec<Failure>,
}

impl Report {
    /// A lone partial move also needs a revision bump and an index save.
    pub fn index_changed(&self) -> bool {
        self.moved != 0 || self.failures.iter().any(|f| matches!(f, Failure::Document(_)))
    }
}

#[cfg(test)]
mod tests;
