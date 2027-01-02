//! A receipt lasts only until the result dialog closes. Never guess a
//! Trash name: Finder can rename colliding screenshots independently.
use super::super::rename::move_exclusive;
use super::{checksum, doc_path_for, fs, io, Files, HashMap, HistoryIndex, Member, Path, PathBuf, Plan, Report};

pub enum TrashMove {
    Failed,
    /// The system may accept a move without returning the destination.
    Moved(Option<PathBuf>),
}

struct Receipt {
    member: Member,
    image: PathBuf,
    document: Option<PathBuf>,
}

#[derive(Default)]
pub struct Undo(Vec<Receipt>);

impl Plan {
    /// Preserve the committed row and actual destinations only for complete
    /// moves. Partial sidecars keep the existing orphan recovery behavior.
    pub fn apply_recoverable(
        self,
        index: &mut HistoryIndex,
        mut trash: impl FnMut(&Path) -> TrashMove,
    ) -> (Report, Undo) {
        let candidates: Vec<_> = self
            .groups
            .iter()
            .flat_map(|(_, targets)| targets)
            .map(|m| {
                let mut member = m.clone();
                if let Some(current) = index.get(&member.item.path) {
                    member.item = current.clone();
                }
                member
            })
            .collect();
        let mut paths = HashMap::new();
        let report = self.apply(index, |path| match trash(path) {
            TrashMove::Failed => false,
            TrashMove::Moved(destination) => {
                if let Some(dest) = destination {
                    paths.insert(path.to_owned(), dest);
                }
                true
            }
        });
        let receipts = candidates
            .into_iter()
            .filter_map(|member| {
                let image = paths.remove(&member.item.path)?;
                let document = match &member.item.document {
                    Some(doc) => Some(paths.remove(doc)?),
                    None => None,
                };
                Some(Receipt { member, image, document })
            })
            .collect();
        (report, Undo(receipts))
    }
}

impl Undo {
    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// Call under the index lock on a worker. Check the original identities
    /// and bytes in Trash and refuse any newly occupied destination, even
    /// an unindexed editable sibling or dangling symlink.
    pub fn restore(self, index: &mut HistoryIndex) -> usize {
        let mut restored = 0;
        for receipt in self.0 {
            if receipt.put_back(index) {
                index.items.push(receipt.member.item);
                restored += 1;
            }
        }
        if restored != 0 {
            index.sort();
        }
        restored
    }
}

impl Receipt {
    fn put_back(&self, index: &HistoryIndex) -> bool {
        let row = &self.member.item;
        let sibling = doc_path_for(&row.path);
        let free = |p: &Path| {
            !index.items.iter().any(|item| item.path == p || item.document.as_deref() == Some(p))
                && fs::symlink_metadata(p).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        };
        let files = self.member.files;
        let Some(contents) = self.member.contents else { return false };
        if !free(&row.path) || !free(&sibling) || checksum(&self.image, files.image) != Some(contents.image) {
            return false;
        }
        match (&self.document, files.document, contents.document) {
            (Some(path), Some(id), Some(hash)) if checksum(path, id) == Some(hash) => {}
            (None, None, None) => {}
            _ => return false,
        }
        if move_exclusive(&self.image, &row.path).is_err() {
            return false;
        }
        if let Some(doc) = &self.document {
            if move_exclusive(doc, &sibling).is_err() {
                if checksum(&row.path, files.image) == Some(contents.image) {
                    let _ = move_exclusive(&row.path, &self.image);
                }
                return false;
            }
        }
        Files::read(row) == Some(files) && self.member.contents_match()
    }
}
