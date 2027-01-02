//! Per-capture annotation styles. Freeze checked rows before the modal preview.
use super::{classify, FileClass, HistoryIndex, HistoryItem, HistorySearch, ItemKind, SourceFile};
use crate::annotate::AnnotationTemplate;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Eq)]
struct Target {
    path: PathBuf,
    kind: ItemKind,
    document: Option<PathBuf>,
    file: Option<SourceFile>,
    created: u64,
    archived: bool,
    previous: Option<AnnotationTemplate>,
}

impl Target {
    fn current(&self, item: &HistoryItem) -> bool {
        self.kind == item.kind
            && self.document == item.document
            && self.file == item.file_identity
            && self.created == item.created_at
            // Archive and restore move a row without changing its file identity.
            && self.archived == item.archived
            && self.previous == item.annotation_template
    }

    fn readable(&self) -> bool {
        let valid = matches!(
            (self.kind, classify(&self.path)),
            (ItemKind::Screenshot, Some(FileClass::Image)) | (ItemKind::Document, Some(FileClass::Document))
        );
        let current = std::fs::symlink_metadata(&self.path).ok().and_then(|m| SourceFile::from_metadata(&m));
        valid && current.is_some_and(|file| file.len != 0 && Some(file) == self.file)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct CheckedAnnotations(Vec<Target>);

impl std::fmt::Debug for CheckedAnnotations {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckedAnnotations").field("count", &self.len()).finish_non_exhaustive()
    }
}

impl HistorySearch {
    pub fn checked_annotations(&self) -> CheckedAnnotations {
        CheckedAnnotations(
            self.checked_items()
                .map(|item| Target {
                    path: item.path.clone(),
                    kind: item.kind,
                    document: item.document.clone(),
                    file: item.file_identity,
                    created: item.created_at,
                    archived: item.archived,
                    previous: item.annotation_template,
                })
                .collect(),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Applied,
    Unchanged,
    Recording,
    Changed,
    Missing,
    SaveFailed,
}

pub struct Report {
    pub rows: Vec<(PathBuf, Outcome)>,
}

impl Report {
    pub fn count(&self, status: Outcome) -> usize {
        self.rows.iter().filter(|(_, s)| *s == status).count()
    }
}

impl CheckedAnnotations {
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn eligible(&self) -> usize {
        self.0.iter().filter(|t| t.kind != ItemKind::Recording).count()
    }
    pub fn assigned(&self) -> usize {
        self.0.iter().filter(|t| t.kind != ItemKind::Recording && t.previous.is_some()).count()
    }

    /// Run on the preference queue under the live index lock. Skip conflicts
    /// independently. If the one atomic save fails, undo only staged changes.
    pub fn apply(self, index: &mut HistoryIndex, path: &Path, template: Option<AnnotationTemplate>) -> Report {
        let mut positions = HashMap::new();
        for (i, item) in index.items.iter().enumerate() {
            positions.entry(item.path.as_path()).and_modify(|slot| *slot = None).or_insert(Some(i));
        }
        let mut undo = Vec::new();
        let mut rows = Vec::with_capacity(self.len());
        for target in self.0 {
            let outcome = if target.kind == ItemKind::Recording {
                Outcome::Recording
            } else if let Some(&Some(i)) = positions.get(target.path.as_path()) {
                let item = &index.items[i];
                if !target.current(item) {
                    Outcome::Changed
                } else if !target.readable() {
                    Outcome::Missing
                } else if template == item.annotation_template {
                    Outcome::Unchanged
                } else {
                    undo.push((i, item.annotation_template));
                    Outcome::Applied
                }
            } else {
                Outcome::Changed
            };
            rows.push((target.path, outcome));
        }
        for &(i, _) in &undo {
            index.items[i].annotation_template = template;
        }
        if !undo.is_empty() && index.save(path).is_err() {
            for (i, old) in undo {
                index.items[i].annotation_template = old;
            }
            for (_, result) in &mut rows {
                if *result == Outcome::Applied {
                    *result = Outcome::SaveFailed;
                }
            }
        }
        Report { rows }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{FileMeta, Filter};
    use std::{fs, rc::Rc};

    fn checked(index: &HistoryIndex) -> CheckedAnnotations {
        let mut search = HistorySearch::new(Rc::new(index.items.clone()), Filter::All, "");
        search.set_all_selected(true);
        search.checked_annotations()
    }

    #[test]
    fn batch_template_revalidates_individual_items_and_preserves_other_edits() {
        let dir = std::env::temp_dir().join(format!("batch-template-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("index.json");
        let mut index = HistoryIndex::default();
        for (name, kind) in [
            ("first.png", ItemKind::Screenshot),
            ("clip.mov", ItemKind::Recording),
            ("gone.png", ItemKind::Screenshot),
            ("conflict.png", ItemKind::Screenshot),
            ("last.lumora", ItemKind::Document),
        ] {
            let file = dir.join(name);
            fs::write(&file, b"synthetic").unwrap();
            index.items.push(HistoryItem::new(file.clone(), kind, FileMeta::of(&file).unwrap()));
        }
        let before = index.to_json();
        assert!(!before.contains("annotation_template"));
        let targets = checked(&index);
        assert_eq!((targets.len(), targets.eligible(), targets.assigned()), (5, 4, 0));
        assert!(!format!("{targets:?}").contains("first.png"));
        fs::remove_file(&index.items[2].path).unwrap();
        index.items[3].annotation_template = Some(AnnotationTemplate::red_arrow());
        index.items[0].details.note = "late note".into();
        let style = Some(AnnotationTemplate::blue_box());
        let report = targets.apply(&mut index, &path, style);
        assert_eq!(
            report.rows.iter().map(|row| row.1).collect::<Vec<_>>(),
            [Outcome::Applied, Outcome::Recording, Outcome::Missing, Outcome::Changed, Outcome::Applied,]
        );
        let saved = HistoryIndex::load(&path).unwrap();
        assert_eq!(saved.get(&dir.join("last.lumora")).unwrap().annotation_template, style);
        assert_eq!(saved.get(&dir.join("first.png")).unwrap().details.note, "late note");
        assert_eq!(
            saved.get(&dir.join("conflict.png")).unwrap().annotation_template,
            Some(AnnotationTemplate::red_arrow())
        );
        let original = index.items.clone();
        let failed = checked(&index).apply(&mut index, &dir, None);
        assert_eq!(failed.count(Outcome::SaveFailed), 3);
        assert_eq!(index.items, original);
        let cleared = checked(&index).apply(&mut index, &path, None);
        assert_eq!(cleared.count(Outcome::Applied), 3);
        assert_eq!(checked(&index).apply(&mut index, &dir, None).count(Outcome::Unchanged), 3);
        assert!(!HistoryIndex::load(&path).unwrap().to_json().contains("annotation_template"));
        fs::remove_dir_all(dir).unwrap();
    }
}
