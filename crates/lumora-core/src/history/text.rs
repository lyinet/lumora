//! Text actions on saved captures, independent of Vision and AppKit.
use super::{HistoryIndex, HistoryItem, ItemKind, Msg, SourceFile, OCR_TEXT_MAX_CHARS};

impl HistoryItem {
    /// Verify the saved file identity off the main thread before using its OCR.
    pub fn check_source(&self) -> Result<(), Msg> {
        let file = SourceFile::of(&self.path).ok_or(Msg::HistoryMissingFile)?;
        if self.file_identity != Some(file)
            || (self.size_bytes, self.modified_at) != (file.len, file.modified_seconds())
        {
            return Err(Msg::HistoryTextChanged);
        }
        Ok(())
    }

    /// Run off the main thread. A blank backfill can also mean Vision
    /// previously failed. Retry it on demand. An entry at the index limit
    /// may be an excerpt, so obtain the whole text for the clipboard.
    pub fn text_for_copy(&self, recognize: impl FnOnce() -> Option<String>) -> Result<String, Msg> {
        if self.kind == ItemKind::Recording {
            return Err(Msg::ToastNoText);
        }
        self.check_source()?;
        if let Some(text) = self.ocr_text.as_deref() {
            if !text.trim().is_empty() && text.chars().count() < OCR_TEXT_MAX_CHARS {
                return Ok(text.trim().to_owned());
            }
        }
        let text = recognize();
        // A failed decode may itself be the result of a replacement or
        // deletion. Let the caller refresh stale history in that case too.
        self.check_source()?;
        let text = text.ok_or(Msg::ToastTextFailed)?;
        let text = text.trim();
        if text.is_empty() {
            return Err(Msg::ToastNoText);
        }
        Ok(text.to_owned())
    }

    pub(super) fn same_source(&self, other: &Self) -> bool {
        self.path == other.path
            && self.kind == other.kind
            && self.file_identity == other.file_identity
            && self.size_bytes == other.size_bytes
            && self.modified_at == other.modified_at
    }
}

impl HistoryIndex {
    /// Consult the committed row even if the window still shows the old text.
    /// A delayed copy may also have populated its own bounded excerpt.
    pub fn matches_text_copy(&self, source: &HistoryItem, text: Option<&str>) -> bool {
        let Some(item) = self.get(&source.path) else { return false };
        if !item.same_source(source) {
            return false;
        }
        let Some(text) = text else { return true };
        item.ocr_text == source.ocr_text || item.ocr_text.as_deref() == Some(super::ocr_excerpt(text))
    }

    /// Store a bounded excerpt without overwriting a newer editor result
    /// or resurrecting a deleted file.
    pub fn cache_copy_text(&mut self, source: &HistoryItem, text: &str) -> bool {
        let Some(item) = self.get(&source.path) else { return false };
        if !item.same_source(source)
            || item.kind == ItemKind::Recording
            || item.ocr_text.as_deref().is_some_and(|s| !s.trim().is_empty())
            || text.trim().is_empty()
        {
            return false;
        }
        self.set_ocr_text(&source.path, text)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::history::{index_path, FileMeta, Filter, HistorySearch};

    struct Sandbox(PathBuf);

    impl Sandbox {
        fn new() -> Self {
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("lumora-history-{}-{stamp}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        fn capture(&self, name: &str) -> HistoryItem {
            let path = self.0.join(name);
            fs::write(&path, b"capture").unwrap();
            let meta = FileMeta::of(&path).unwrap();
            HistoryItem::new(path, ItemKind::Screenshot, meta)
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn saved_capture_is_searchable_and_copyable_after_restart() {
        let dir = Sandbox::new();
        let path = index_path(&dir.0);
        let source = dir.capture("April.png");
        let mut index = HistoryIndex::default();
        index.upsert(source.clone());
        index.save(&path).unwrap();
        let mut index = HistoryIndex::load(&path).unwrap();
        let text = source.text_for_copy(|| Some("  春天\nBlue SKY  ".into())).unwrap();
        assert!(index.cache_copy_text(&source, &text));
        index.save(&path).unwrap();

        let mut index = HistoryIndex::load(&path).unwrap();
        let item = index.get(&source.path).unwrap();
        assert_eq!(item.text_for_copy(|| panic!("cache miss")).unwrap(), "春天\nBlue SKY");
        assert!(item.matches(Filter::Screenshots, "april 春天 sky"));
        assert!(!index.cache_copy_text(&source, "late result"));
        index.upsert(source.clone());
        assert_eq!(index.items.len(), 1);
        assert_eq!(index.items[0].ocr_text.as_deref(), Some("春天\nBlue SKY"));
        fs::write(&source.path, b"edited capture").unwrap();
        let meta = FileMeta::of(&source.path).unwrap();
        index.upsert(HistoryItem::new(source.path.clone(), source.kind, meta));
        assert!(index.items[0].wants_ocr());
        assert!(!index.cache_copy_text(&source, "stale"));
        assert!(index.remove(&source.path));
        assert!(!index.cache_copy_text(&source, "gone"));
        index.save(&path).unwrap();
        assert!(HistoryIndex::load(&path).unwrap().items.is_empty());
    }

    #[test]
    fn text_scope_survives_edits_filters_and_snapshot_replacement() {
        let dir = Sandbox::new();
        let mut name = dir.capture("report.png");
        name.document = Some(dir.0.join("memo.lumora"));
        name.ocr_text = Some("春天".into());
        let mut both = dir.capture("other.png");
        both.ocr_text = Some("REPORT\n春天".into());
        let mut blank = dir.capture("none.png");
        blank.ocr_text = Some("  \n".into());
        let mut movie = dir.capture("report.mov");
        movie.kind = ItemKind::Recording;
        let rows = Rc::new(vec![name, both.clone(), blank, movie]);
        let mut search = HistorySearch::new(rows.clone(), Filter::All, "report 春");
        assert_eq!(search.len(), 2);
        search.set_all_selected(true);
        search.set_text_only(true);
        assert!(search.selected().is_empty());
        assert_eq!(search.get(0), Some(&both));
        assert_eq!(search.len(), 1);
        search.set_query("report 春天");
        assert_eq!(search.len(), 1);
        search.set_query("memo 春");
        assert!(search.is_empty());
        search.set_query(" ");
        assert_eq!(search.len(), 2);
        search.set_filter(Filter::Recordings);
        assert!(search.is_empty());
        search.set_filter(Filter::Screenshots);
        search.set_query("re");
        search.replace_items(Rc::new(rows.as_ref().clone()), 120);
        assert_eq!(search.len(), 1);
        search.set_text_only(false);
        assert_eq!(search.len(), 2);
    }

    #[test]
    fn live_backfill_enters_empty_and_typed_text_searches() {
        let dir = Sandbox::new();
        for query in ["", "書 blue"] {
            let source = dir.capture("page.png");
            let mut index = HistoryIndex::default();
            index.upsert(source.clone());
            let mut rows = Rc::new(index.items.clone());
            let mut search = HistorySearch::new(rows.clone(), Filter::Screenshots, query);
            search.set_text_only(true);
            assert!(search.is_empty());
            let (_, patch) = index.backfill_ocr_batch(vec![(0, source, "Blue 書".to_owned())], true);
            assert!(search.try_patch_ocr(&mut rows, patch.unwrap()));
            assert!(search.replace_items(rows, 120));
            assert_eq!(search.len(), 1);
            assert_eq!(search.get(0).unwrap().ocr_text.as_deref(), Some("Blue 書"));
        }
    }

    #[test]
    fn empty_failed_missing_or_replaced_sources_do_not_yield_clipboard_text() {
        let dir = Sandbox::new();
        let mut item = dir.capture("note.png");
        item.ocr_text = Some(String::new());
        assert_eq!(item.text_for_copy(|| Some(" \n".into())), Err(Msg::ToastNoText));
        assert_eq!(item.text_for_copy(|| None), Err(Msg::ToastTextFailed));
        assert_eq!(item.text_for_copy(|| Some("retry".into())).unwrap(), "retry");
        item.kind = ItemKind::Recording;
        assert_eq!(item.text_for_copy(|| unreachable!()), Err(Msg::ToastNoText));
        item.kind = ItemKind::Screenshot;
        let result = item.text_for_copy(|| {
            fs::write(&item.path, b"replacement").unwrap();
            Some("old text".into())
        });
        assert_eq!(result, Err(Msg::HistoryTextChanged));
        item.ocr_text = Some("cached".into());
        assert_eq!(item.text_for_copy(|| unreachable!()), Err(Msg::HistoryTextChanged));
        fs::remove_file(&item.path).unwrap();
        assert_eq!(item.text_for_copy(|| unreachable!()), Err(Msg::HistoryMissingFile));
    }

    #[test]
    fn document_retries_blank_ocr_and_reports_removal_during_decode() {
        let dir = Sandbox::new();
        let mut doc = dir.capture("notes.lumora");
        doc.kind = ItemKind::Document;
        doc.ocr_text = Some("  ".into());
        let mut index = HistoryIndex::default();
        index.upsert(doc.clone());
        let text = doc.text_for_copy(|| Some("line 1\n第二行".into())).unwrap();
        assert!(index.cache_copy_text(&doc, &text));
        let saved = index.get(&doc.path).unwrap();
        assert_eq!(saved.text_for_copy(|| unreachable!()).unwrap(), text);
        assert!(saved.matches(Filter::Documents, "line 第二"));
        let result = doc.text_for_copy(|| {
            fs::remove_file(&doc.path).unwrap();
            None
        });
        assert_eq!(result, Err(Msg::HistoryMissingFile));
    }

    #[test]
    fn delayed_copy_rejects_newer_editor_text_on_the_same_file() {
        let dir = Sandbox::new();
        let source = dir.capture("page.png");
        let mut index = HistoryIndex::default();
        index.upsert(source.clone());
        assert!(index.cache_copy_text(&source, "first"));
        assert!(index.matches_text_copy(&source, Some("first")));
        let cached = index.get(&source.path).unwrap().clone();
        assert!(index.set_ocr_text(&source.path, "edited"));
        assert!(!index.matches_text_copy(&source, Some("first")));
        assert!(!index.matches_text_copy(&cached, Some("first")));
        assert!(index.matches_text_copy(index.get(&source.path).unwrap(), Some("edited")));
        index.items[0].size_bytes += 1;
        assert!(!index.matches_text_copy(&source, Some("edited")));
        assert!(index.remove(&source.path));
        assert!(!index.matches_text_copy(&cached, Some("first")));
    }

    #[test]
    fn index_bounds_unicode_but_copy_returns_the_full_recognition() {
        let dir = Sandbox::new();
        let mut index = HistoryIndex::default();
        let source = dir.capture("long.png");
        index.upsert(source.clone());
        let full = "字".repeat(OCR_TEXT_MAX_CHARS + 1);
        assert!(index.cache_copy_text(&source, &full));
        let row = &index.items[0];
        assert_eq!(row.ocr_text.as_ref().unwrap().chars().count(), OCR_TEXT_MAX_CHARS);
        assert!(index.matches_text_copy(&source, Some(&full)));
        assert_eq!(row.text_for_copy(|| Some(full.clone())).unwrap(), full);
    }
}
