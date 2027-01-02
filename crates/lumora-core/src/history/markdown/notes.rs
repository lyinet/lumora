//! Freeze matching screenshots on the main thread. Source checks and Markdown
//! writes run on the export queue, separated by a read-only preview.
use super::{code_span, format_utc, inline, ocr_block, HistoryItem, ItemKind, Language, Msg, OcrRow, SourceFile};
use crate::export::{write_notes, PackageError};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write;
use std::path::Path;

struct Entry {
    title: String,
    capture: OcrRow,
}

impl Entry {
    fn current(&self) -> bool {
        let Some(expected) = self.capture.file_identity else { return false };
        std::fs::symlink_metadata(&self.capture.path).ok().and_then(|m| SourceFile::from_metadata(&m)) == Some(expected)
    }
}

pub struct TaggedNotes {
    rows: Vec<Entry>,
    // A screenshot may occur in several notes. Keep only one copy of its OCR.
    groups: BTreeMap<String, Vec<usize>>,
}

pub struct NotePreview {
    notes: TaggedNotes,
    skipped: usize,
}

impl TaggedNotes {
    pub fn tags(items: &[HistoryItem]) -> Vec<String> {
        items
            .iter()
            .filter(|item| item.kind == ItemKind::Screenshot)
            .flat_map(|item| item.tags.iter())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .cloned()
            .collect()
    }

    pub fn select(items: &[HistoryItem], tags: Vec<String>) -> Result<Self, Msg> {
        if tags.is_empty() {
            return Err(Msg::HistoryNotesEmpty);
        }
        let mut groups: BTreeMap<_, _> = tags.into_iter().map(|tag| (tag, Vec::new())).collect();
        let mut rows = Vec::new();
        let mut selected_paths = HashSet::new();
        for item in items.iter().filter(|item| item.kind == ItemKind::Screenshot) {
            let mut matched = false;
            for tag in &item.tags {
                if let Some(group) = groups.get_mut(tag) {
                    group.push(rows.len());
                    matched = true;
                }
            }
            if matched {
                selected_paths.insert(&item.path);
                rows.push(Entry { title: item.display_title().into_owned(), capture: OcrRow::new(item) });
            }
        }
        // Every selected path must have one owner across both sections.
        // The second record may have different tags or a different kind.
        if items.iter().filter(|item| selected_paths.contains(&item.path)).count() != selected_paths.len() {
            return Err(Msg::HistoryNotesConflict);
        }
        if groups.values().any(Vec::is_empty) {
            return Err(Msg::HistoryNotesChanged);
        }
        Ok(Self { rows, groups })
    }

    pub fn preview(mut self) -> NotePreview {
        let mut skipped = 0;
        for row in &mut self.rows {
            if row.capture.text.is_none() || !row.current() {
                row.capture.text = None;
                skipped += 1;
            }
        }
        NotePreview { notes: self, skipped }
    }
}

// A unique ordinal protects against case folding, punctuation replacement and
// truncation. Only safe characters reach the relative Markdown link.
fn filename(number: usize, tag: &str) -> String {
    let stem: String = tag.chars().take(48).map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
    format!("{number:03}-{stem}.md")
}

impl NotePreview {
    pub fn matched(&self) -> usize {
        self.notes.rows.len()
    }

    pub fn skipped(&self) -> usize {
        self.skipped
    }

    pub fn saved(&self) -> usize {
        self.matched() - self.skipped
    }

    /// Matching and skipped counts within each tag can overlap across groups.
    pub fn groups(&self) -> impl ExactSizeIterator<Item = (&str, usize, usize)> {
        self.notes.groups.iter().map(|(tag, indices)| {
            let skipped = indices.iter().filter(|&&i| self.notes.rows[i].capture.text.is_none()).count();
            (tag.as_str(), indices.len(), skipped)
        })
    }

    fn sources_current(&self) -> bool {
        self.notes.rows.iter().all(|row| row.capture.text.is_none() || row.current())
    }

    pub fn write(&self, parent: &Path, lang: Language) -> Result<String, Msg> {
        if self.saved() == 0 {
            return Err(Msg::HistoryNotesNoText);
        }
        // Never silently change the counts or output stale text after approval.
        if !self.sources_current() {
            return Err(Msg::HistoryNotesChanged);
        }
        let mut index = format!("# {}\n\n", Msg::HistoryNotesTitle.text(lang));
        let mut files = Vec::with_capacity(self.notes.groups.len());
        for (i, (tag, count, skipped)) in self.groups().enumerate() {
            let name = filename(i + 1, tag);
            let mut heading = String::new();
            code_span(&mut heading, tag);
            let summary = super::format_args_into(Msg::HistoryNotesGroup.text(lang), &[&count, &skipped]);
            writeln!(index, "- [{:03}]({name}) · {heading} · {summary}", i + 1).unwrap();
            files.push((name, heading, summary, &self.notes.groups[tag]));
        }
        let notes = files.into_iter().map(|(name, heading, summary, indices)| {
            let mut body = format!("# {heading}\n\n{summary}\n\n");
            for &i in indices {
                let row = &self.notes.rows[i];
                body.push_str("## ");
                inline(&mut body, &row.title);
                write!(body, "\n\n{}\n\n", format_utc(row.capture.created_at)).unwrap();
                match &row.capture.text {
                    Some(text) => ocr_block(&mut body, text),
                    None => writeln!(body, "{}\n", Msg::HistoryNotesSkipped.text(lang)).unwrap(),
                }
            }
            (name, body)
        });
        write_notes(parent, notes, index, || self.sources_current()).map_err(|e| match e {
            PackageError::Source => Msg::HistoryNotesChanged,
            PackageError::Incomplete => Msg::HistoryNotesIncomplete,
            _ => Msg::HistoryNotesFailed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::FileMeta;
    use std::fs;
    use std::path::PathBuf;

    fn folder(case: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("note-package-{case}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    fn item(dir: &Path, name: &str, text: &str) -> HistoryItem {
        let path = dir.join(name);
        fs::write(&path, b"virtual image").unwrap();
        let meta = FileMeta::of(&path).unwrap();
        let mut row = HistoryItem::new(path, ItemKind::Screenshot, meta);
        row.ocr_text = Some(text.into());
        row
    }

    #[test]
    fn exact_tags_colliding_stems_safe_links_and_literal_markdown() {
        let dir = folder("links");
        fs::create_dir(dir.join("Lumora OCR")).unwrap();
        let mut shared = item(&dir, "image.png", "first\n```\n# literal");
        let tag = "長".repeat(200);
        shared.tags.extend(["../x".into(), "..:x".into(), "Untagged".into(), "A".into(), "a".into(), tag.clone()]);
        let untagged = item(&dir, "other.png", "second");
        let tags = TaggedNotes::tags(std::slice::from_ref(&shared));
        let plan = TaggedNotes::select(&[shared, untagged], tags).unwrap().preview();
        assert_eq!((plan.saved(), plan.groups().len(), plan.skipped()), (1, 6, 0));
        let folder = plan.write(&dir, Language::En).unwrap();
        assert_eq!(folder, "Lumora OCR (2)");
        let root = dir.join(folder);
        let index = fs::read_to_string(root.join("index.md")).unwrap();
        assert!(index.contains(&tag) && index.contains("`../x`") && index.contains("`..:x`"));
        assert!(!index.contains("image.png") && !index.contains("first"));
        let mut links = std::collections::HashSet::new();
        for line in index.lines().filter(|s| s.starts_with("- [")) {
            let name = line.split_once("](").unwrap().1.split_once(')').unwrap().0;
            assert!(name.ends_with(".md") && name.len() <= 255);
            assert_eq!(Path::new(name).components().count(), 1);
            assert!(links.insert(name.to_lowercase()));
            let body = fs::read_to_string(root.join(name)).unwrap();
            assert!(!body.contains(dir.to_str().unwrap()));
            assert!(body.contains("````text\nfirst\n```\n# literal\n````"));
            assert!(!body.contains("second"));
        }
        assert_eq!(links.len(), 6);
        assert_eq!(fs::read_dir(root).unwrap().count(), 7);
        assert_eq!(fs::read_dir(dir.join("Lumora OCR")).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn no_current_ocr_never_creates_a_folder_or_exports_stale_text() {
        let dir = folder("stale");
        assert_eq!(TaggedNotes::select(&[], vec![]).err(), Some(Msg::HistoryNotesEmpty));
        assert_eq!(TaggedNotes::select(&[], vec!["absent".into()]).err(), Some(Msg::HistoryNotesChanged));
        let mut unknown = item(&dir, "unknown.png", "no identity");
        fs::remove_file(&unknown.path).unwrap();
        unknown.file_identity = None;
        let mut recording = item(&dir, "clip.mov", "no recording");
        recording.kind = ItemKind::Recording;
        let replaced = item(&dir, "replaced.png", "earlier");
        let old = replaced.path.clone();
        let blank = item(&dir, "blank.png", "　\n");
        let mut rows = [unknown, recording, replaced, blank];
        for row in &mut rows {
            row.tags.insert("A".into());
        }
        let plan = TaggedNotes::select(&rows, vec!["A".into()]).unwrap();
        fs::write(old, b"changed size").unwrap();
        let preview = plan.preview();
        assert_eq!(preview.groups().collect::<Vec<_>>(), [("A", 3, 3)]);
        assert_eq!(preview.write(&dir, Language::En), Err(Msg::HistoryNotesNoText));
        assert!(!dir.join("Lumora OCR").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn changed_screenshot_before_index_publication_rolls_back_every_note() {
        let dir = folder("during-write");
        let mut source = item(&dir, "shot.png", "before");
        source.tags.insert("A".into());
        let path = source.path.clone();
        let preview = TaggedNotes::select(&[source], vec!["A".into()]).unwrap().preview();
        let root = dir.join("Lumora OCR");
        let notes = [("one.md".into(), "1".into()), ("two.md".into(), "2".into())];
        let result = write_notes(&dir, notes, "index".into(), || {
            assert!(root.join("one.md").exists() && root.join("two.md").exists());
            assert!(!root.join("index.md").exists());
            fs::write(&path, b"replacement").unwrap();
            preview.sources_current()
        });
        assert_eq!(result, Err(PackageError::Source));
        assert!(!root.exists());
        assert_eq!(fs::read(path).unwrap(), b"replacement");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mid_write_failure_removes_own_files_and_preserves_foreign_entries() {
        let dir = folder("rollback");
        let first = ("one.md".to_string(), "ok".to_string());
        let invalid = ("../other.md".to_string(), "no".to_string());
        assert_eq!(write_notes(&dir, [first.clone(), invalid], String::new(), || true), Err(PackageError::Destination));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        let root = dir.join("Lumora OCR");
        let result = write_notes(&dir, [first], "ours".into(), || {
            fs::write(root.join("index.md"), b"foreign").unwrap();
            true
        });
        assert_eq!(result, Err(PackageError::Incomplete));
        assert_eq!(fs::read(root.join("index.md")).unwrap(), b"foreign");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
