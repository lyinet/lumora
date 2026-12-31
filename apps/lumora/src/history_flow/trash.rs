//! Keep file moves in confirmation order. A failed sidecar stops that item,
//! but the next capture can still succeed.
use std::path::{Path, PathBuf};

use lumora_core::history::HistoryItem;

pub(super) enum FileMove {
    Missing,
    Moved,
    Failed,
}

#[derive(Default)]
pub(super) struct Batch {
    pub gone: Vec<PathBuf>,
    pub first_failure: Option<String>,
    pub moved_any: bool,
}

pub(super) fn run<'a>(
    items: impl IntoIterator<Item = &'a HistoryItem>,
    move_file: impl FnMut(&Path) -> FileMove,
) -> Batch {
    run_groups(items.into_iter().map(HistoryItem::files), move_file)
}

/// Retention supplies the precise file groups from its confirmed preview.
/// Never rediscover or append sidecars while moving them.
pub(super) fn run_groups(
    groups: impl IntoIterator<Item = Vec<PathBuf>>,
    mut move_file: impl FnMut(&Path) -> FileMove,
) -> Batch {
    let mut batch = Batch::default();
    'items: for files in groups {
        for file in &files {
            match move_file(file) {
                FileMove::Missing => {}
                FileMove::Moved => batch.moved_any = true,
                FileMove::Failed => {
                    batch.first_failure.get_or_insert_with(|| {
                        file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                    });
                    continue 'items;
                }
            }
        }
        if let Some(primary) = files.into_iter().next() {
            batch.gone.push(primary);
        }
    }
    batch
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumora_core::history::{FileMeta, ItemKind};

    fn shot(name: &str) -> HistoryItem {
        HistoryItem::new(name.into(), ItemKind::Screenshot, FileMeta { len: 1, created: 0, modified: 0 })
    }

    #[test]
    fn later_partial_move_preserves_first_error_and_both_failed_rows() {
        let first = shot("a.png");
        let mut second = shot("b.png");
        second.document = Some("b.lumora".into());
        let batch = run([&first, &second], |path| if path == second.path { FileMove::Moved } else { FileMove::Failed });
        assert!(batch.gone.is_empty());
        assert_eq!(batch.first_failure.as_deref(), Some("a.png"));
        assert!(batch.moved_any);
    }

    #[test]
    fn absent_files_can_be_forgotten_but_do_not_signal_a_partial_move() {
        let absent = shot("absent.png");
        let failed = shot("failed.png");
        let batch =
            run([&absent, &failed], |path| if path == absent.path { FileMove::Missing } else { FileMove::Failed });
        assert_eq!(batch.gone, [absent.path]);
        assert_eq!(batch.first_failure.as_deref(), Some("failed.png"));
        assert!(!batch.moved_any);
    }

    #[test]
    fn stop_at_failed_recording_sidecar_then_continue_with_next_item() {
        let mut movie = shot("movie.mov");
        movie.kind = ItemKind::Recording;
        let next = shot("next.png");
        let mut visited = Vec::new();
        let files = movie.files();
        let batch = run([&movie, &next], |path| {
            visited.push(path.to_owned());
            if path == files[1] {
                FileMove::Failed
            } else {
                FileMove::Moved
            }
        });
        assert_eq!(visited, [movie.path, files[1].clone(), next.path.clone()]);
        assert_eq!(batch.gone, [next.path]);
        assert!(batch.moved_any);
        assert_eq!(batch.first_failure.as_deref(), files[1].to_str());
    }
}
