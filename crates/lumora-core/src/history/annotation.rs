//! Per-capture annotation styles. Freeze checked rows before the modal preview.
use super::checked_edit::persist;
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
    Decode,
    UndoBlocked,
    SaveFailed,
}

pub struct Report {
    pub rows: Vec<(PathBuf, Outcome)>,
    pub restoring: bool,
    /// Only a successful forward write can replace the session's undo slot.
    pub undo: Option<TemplatePlan>,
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

    pub fn plan(self, template: Option<AnnotationTemplate>) -> TemplatePlan {
        let changes = self.0.into_iter().map(|target| Change { target, template, failed: None }).collect();
        TemplatePlan { changes, restoring: false }
    }

    pub fn apply(self, index: &mut HistoryIndex, path: &Path, template: Option<AnnotationTemplate>) -> Report {
        self.plan(template).apply(index, path)
    }
}

#[derive(Clone)]
pub struct Change {
    target: Target,
    template: Option<AnnotationTemplate>,
    failed: Option<Outcome>,
}

impl Change {
    pub fn path(&self) -> &Path {
        &self.target.path
    }

    pub fn before(&self) -> Option<AnnotationTemplate> {
        self.target.previous
    }

    pub fn after(&self) -> Option<AnnotationTemplate> {
        self.template
    }

    /// None means the row is ready to change, never a published success.
    pub fn skip(&self) -> Option<Outcome> {
        if self.target.kind == ItemKind::Recording {
            Some(Outcome::Recording)
        } else {
            self.failed.or_else(|| (self.before() == self.after()).then_some(Outcome::Unchanged))
        }
    }

    fn reverse(&self) -> Self {
        let mut reverse = self.clone();
        std::mem::swap(&mut reverse.target.previous, &mut reverse.template);
        reverse
    }
}

/// A page owns only its thumbnails. The full plan carries paths and styles,
/// never the original images, document contents or a copy of the OCR index.
#[derive(Clone)]
pub struct TemplatePlan {
    changes: Vec<Change>,
    restoring: bool,
}

impl TemplatePlan {
    pub const PAGE: usize = 8;

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn restoring(&self) -> bool {
        self.restoring
    }

    pub fn review_page<T>(
        &mut self,
        start: usize,
        mut load: impl FnMut(&Path, ItemKind) -> Option<T>,
    ) -> Vec<Option<T>> {
        self.changes
            .iter_mut()
            .skip(start)
            .take(Self::PAGE)
            .map(|change| {
                let target = &change.target;
                if target.kind == ItemKind::Recording {
                    return None;
                }
                if !target.readable() {
                    change.failed = Some(Outcome::Missing);
                    return None;
                }
                let image = load(&target.path, target.kind);
                change.failed = image.is_none().then_some(Outcome::Decode);
                image
            })
            .collect()
    }

    /// Forward changes are independent. Undo restores every successful change
    /// in one publication or leaves both the index and undo slot intact.
    pub fn apply(&self, index: &mut HistoryIndex, path: &Path) -> Report {
        let mut positions = HashMap::new();
        for (i, item) in index.items.iter().enumerate() {
            positions.entry(item.path.as_path()).and_modify(|slot| *slot = None).or_insert(Some(i));
        }
        let mut staged = Vec::new();
        let mut rows = Vec::with_capacity(self.changes.len());
        for change in &self.changes {
            let target = &change.target;
            let outcome = if target.kind == ItemKind::Recording {
                Outcome::Recording
            } else if let Some(&Some(i)) = positions.get(target.path.as_path()) {
                if !target.current(&index.items[i]) {
                    Outcome::Changed
                } else if !target.readable() {
                    Outcome::Missing
                } else if let Some(reason) = change.skip() {
                    reason
                } else {
                    staged.push((i, change));
                    Outcome::Applied
                }
            } else {
                Outcome::Changed
            };
            rows.push((target.path.clone(), outcome));
        }
        let mut report = Report { rows, restoring: self.restoring, undo: None };
        if staged.is_empty() {
            return report;
        }
        let failure = if self.restoring && staged.len() != self.changes.len() {
            Some(Outcome::UndoBlocked)
        } else {
            let mut next = index.clone();
            for &(i, change) in &staged {
                next.items[i].annotation_template = change.after();
            }
            // History can be populated by its first scan before the first save.
            // Never recreate a missing index for an undo.
            let saved = if !self.restoring && matches!(path.try_exists(), Ok(false)) {
                next.save(path).is_ok()
            } else {
                persist(index, &next, path, || staged.iter().all(|(_, c)| c.target.readable())).is_ok()
            };
            if saved {
                *index = next;
                if !self.restoring {
                    report.undo =
                        Some(Self { changes: staged.iter().map(|(_, c)| c.reverse()).collect(), restoring: true });
                }
                None
            } else {
                Some(Outcome::SaveFailed)
            }
        };
        if let Some(reason) = failure {
            for (_, result) in &mut report.rows {
                if *result == Outcome::Applied {
                    *result = reason;
                }
            }
        }
        report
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

    #[test]
    fn preview_pages_skip_bad_images_and_only_reverse_successful_rows() {
        let dir = std::env::temp_dir().join(format!("preview-templates-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("index.json");
        let mut index = HistoryIndex::default();
        for i in 0..=TemplatePlan::PAGE {
            let file = dir.join(format!("{i}.png"));
            fs::write(&file, b"synthetic").unwrap();
            let mut item = HistoryItem::new(file.clone(), ItemKind::Screenshot, FileMeta::of(&file).unwrap());
            item.created_at = 100 - i as u64;
            item.annotation_template = match i {
                0 => Some(AnnotationTemplate::red_arrow()),
                2 => Some(AnnotationTemplate::blue_box()),
                _ => None,
            };
            index.items.push(item);
        }
        index.save(&path).unwrap();
        let original = index.clone();
        let mut plan = checked(&index).plan(Some(AnnotationTemplate::blue_box()));
        let images = plan.review_page(0, |p, _| (p != dir.join("1.png")).then_some(()));
        assert_eq!(images.len(), TemplatePlan::PAGE);
        assert_eq!(plan.changes()[1].skip(), Some(Outcome::Decode));
        assert_eq!(plan.changes()[2].skip(), Some(Outcome::Unchanged));
        assert_eq!(plan.review_page(TemplatePlan::PAGE, |_, _| Some(())), [Some(())]);
        assert_eq!(HistoryIndex::load(&path).unwrap(), original);
        let report = plan.apply(&mut index, &path);
        assert_eq!(report.count(Outcome::Decode), 1);
        let undo = report.undo.unwrap();
        assert_eq!(undo.changes().len(), original.items.len() - 2);
        assert_eq!(undo.changes()[0].after(), Some(AnnotationTemplate::red_arrow()));
        assert_eq!(undo.changes()[1].after(), None);
        index.items[1].annotation_template = Some(AnnotationTemplate::yellow_highlighter());
        index.items[0].details.note = "late note".into();
        index.save(&path).unwrap();
        let restored = undo.apply(&mut index, &path);
        assert!(restored.restoring && restored.undo.is_none());
        assert_eq!(restored.count(Outcome::Applied), undo.changes().len());
        assert_eq!(index.items[0].details.note, "late note");
        assert_eq!(index.items[1].annotation_template, Some(AnnotationTemplate::yellow_highlighter()));
        for (i, row) in index.items.iter().enumerate() {
            if i != 1 {
                assert_eq!(row.annotation_template, original.items[i].annotation_template);
            }
        }
        assert_eq!(HistoryIndex::load(&path).unwrap(), index);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn undo_clear_checks_each_target_and_disk_before_restoring_anything() {
        let dir = std::env::temp_dir().join(format!("undo-templates-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("index.json");
        let mut index = HistoryIndex::default();
        for (i, style) in [AnnotationTemplate::red_arrow(), AnnotationTemplate::blue_box()].into_iter().enumerate() {
            let file = dir.join(format!("{i}.png"));
            fs::write(&file, b"synthetic").unwrap();
            let mut item = HistoryItem::new(file.clone(), ItemKind::Screenshot, FileMeta::of(&file).unwrap());
            item.annotation_template = Some(style);
            index.items.push(item);
        }
        let original = index.clone();
        let undo = checked(&index).apply(&mut index, &path, None).undo.unwrap();
        let cleared = index.clone();
        index.items[1].annotation_template = Some(AnnotationTemplate::yellow_highlighter());
        let conflict = undo.apply(&mut index, &path);
        assert_eq!(conflict.count(Outcome::Changed), 1);
        assert_eq!(conflict.count(Outcome::UndoBlocked), 1);
        assert!(index.items[0].annotation_template.is_none());
        assert_eq!(HistoryIndex::load(&path).unwrap(), cleared);
        index = cleared.clone();
        let mut disk = serde_json::to_value(&index).unwrap();
        disk["future_field"] = true.into();
        let bytes = serde_json::to_vec(&disk).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert_eq!(undo.apply(&mut index, &path).count(Outcome::SaveFailed), 2);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(index, cleared);
        index.save(&path).unwrap();
        assert_eq!(undo.apply(&mut index, &path).count(Outcome::Applied), 2);
        assert_eq!(HistoryIndex::load(&path).unwrap(), original);
        fs::remove_dir_all(dir).unwrap();
    }
}
