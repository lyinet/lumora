//! Editable display metadata. The original filename, source and OCR stay intact.
use super::{HistoryIndex, HistoryItem, ItemKind, SourceFile};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::path::{Path, PathBuf};

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryDetails {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

impl HistoryDetails {
    pub fn is_empty(&self) -> bool {
        self.title.is_empty() && self.note.is_empty()
    }
}

impl std::fmt::Debug for HistoryDetails {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryDetails").finish_non_exhaustive()
    }
}

/// A modal editor may outlive its original selection or a background scan.
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryDetailsEdit {
    path: PathBuf,
    kind: ItemKind,
    file: Option<SourceFile>,
    created: u64,
    modified: u64,
    size: u64,
    pub previous: HistoryDetails,
    pub updated: HistoryDetails,
}

impl std::fmt::Debug for HistoryDetailsEdit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryDetailsEdit").finish_non_exhaustive()
    }
}

impl HistoryItem {
    pub fn display_title(&self) -> Cow<'_, str> {
        if self.details.title.is_empty() {
            self.file_name_lossy()
        } else {
            Cow::Borrowed(&self.details.title)
        }
    }

    pub fn edit_details(&self) -> HistoryDetailsEdit {
        HistoryDetailsEdit {
            path: self.path.clone(),
            kind: self.kind,
            file: self.file_identity,
            created: self.created_at,
            modified: self.modified_at,
            size: self.size_bytes,
            previous: self.details.clone(),
            updated: self.details.clone(),
        }
    }
}

impl HistoryIndex {
    /// Reject a stale edit without overwriting newer notes or a replaced capture.
    pub fn save_details(&mut self, file: &Path, mut edit: HistoryDetailsEdit) -> std::io::Result<usize> {
        let Some(index) = self.items.iter().position(|item| {
            item.path == edit.path
                && item.kind == edit.kind
                && item.file_identity == edit.file
                && item.created_at == edit.created
                && item.modified_at == edit.modified
                && item.size_bytes == edit.size
                && item.details == edit.previous
        }) else {
            return Ok(0);
        };
        edit.updated.title = edit.updated.title.trim().to_owned();
        edit.updated.note = edit.updated.note.trim().to_owned();
        if edit.previous == edit.updated {
            return Ok(0);
        }
        self.items[index].details = edit.updated;
        if let Err(error) = self.save(file) {
            self.items[index].details = edit.previous;
            return Err(error);
        }
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{FileMeta, Filter, HistorySearch};
    use std::rc::Rc;

    #[test]
    fn history_details_save_search_reload_rescan_rollback_clear_and_stale_edit() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("lumora-details-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("history.json");
        let row = HistoryItem::new(dir.join("sample.png"), ItemKind::Screenshot, FileMeta::default());
        let legacy = serde_json::to_string(&row).unwrap();
        assert!(serde_json::from_str::<serde_json::Value>(&legacy).unwrap().get("details").is_none());
        let mut index = HistoryIndex::default();
        index.items.push(serde_json::from_str(&legacy).unwrap());
        let mut change = row.edit_details();
        change.updated.title = "  草稿 Report  ".into();
        change.updated.note = "  Review\n第二行  ".into();
        assert!(!format!("{change:?}").contains("Review"));
        assert!(index.save_details(&dir, change.clone()).is_err());
        assert_eq!(index.items[0], row);
        assert_eq!(index.save_details(&path, change.clone()).unwrap(), 1);
        assert_eq!(index.save_details(&dir, change).unwrap(), 0);
        let mut restored = HistoryIndex::load(&path).unwrap();
        restored.refresh(vec![row.clone()], |_| None);
        let saved = &restored.items[0];
        assert_eq!(saved.display_title(), "草稿 Report");
        assert_eq!(saved.details.note, "Review\n第二行");
        assert_eq!(saved.path, row.path);
        assert!(saved.matches(Filter::All, "samp report 草稿 REVIEW 第二"));
        let mut search = HistorySearch::new(Rc::new(restored.items.clone()), Filter::All, "REVIEW");
        assert_eq!(search.len(), 1);
        search.set_text_only(true);
        assert!(search.is_empty());
        let mut clear = saved.edit_details();
        clear.updated.note = "　 ".into();
        assert_eq!(restored.save_details(&path, clear).unwrap(), 1);
        let mut restored = HistoryIndex::load(&path).unwrap();
        assert!(!restored.items[0].matches(Filter::All, "review"));
        assert_eq!(restored.items[0].display_title(), "草稿 Report");
        let mut reset = restored.items[0].edit_details();
        reset.updated.title.clear();
        assert_eq!(restored.save_details(&path, reset).unwrap(), 1);
        assert_eq!(HistoryIndex::load(&path).unwrap().items[0], row);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn history_details_follow_document_when_primary_path_changes() {
        let mut index = HistoryIndex::default();
        let mut doc = HistoryItem::new("virtual/test.lumora".into(), ItemKind::Document, FileMeta::default());
        doc.details.note = "remember".into();
        let mut png = HistoryItem::new("virtual/test.png".into(), ItemKind::Screenshot, FileMeta::default());
        png.document = Some(doc.path.clone());
        index.items.push(doc);
        index.refresh(vec![png], |_| None);
        assert_eq!(index.items[0].details.note, "remember");
    }
}
