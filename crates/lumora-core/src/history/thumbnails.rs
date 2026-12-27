//! Serial disk-cache work for the history grid.
use std::io::{self, Write};
use std::path::Path;

// Bound the delay before the first render on a cold cache, even if the
// user has paged through thousands of items. Never buffer decoded images.
const LOOKAHEAD: usize = 16;

/// Deliver disk hits immediately, then let the caller render the misses
/// in request order within each small group. A failed decode is a miss.
/// Recheck the window generation before each probe and each expensive render.
pub fn visit_thumbnails<R, Image>(
    requests: impl IntoIterator<Item = R>,
    current: impl Fn() -> bool,
    mut cached: impl FnMut(&R) -> Option<Image>,
    mut visit: impl FnMut(R, Option<Image>),
) {
    let mut requests = requests.into_iter().peekable();
    let mut misses = Vec::new();
    while requests.peek().is_some() {
        for request in requests.by_ref().take(LOOKAHEAD) {
            if !current() {
                return;
            }
            if let Some(image) = cached(&request) {
                visit(request, Some(image));
            } else {
                misses.push(request);
            }
        }
        for request in misses.drain(..) {
            if !current() {
                return;
            }
            visit(request, None);
        }
    }
}

/// Publish a complete cache PNG with a sibling rename. A crash can lose
/// a recent cache entry. The source is untouched and can regenerate it.
pub fn write_thumbnail(path: &Path, png: &[u8]) -> io::Result<()> {
    crate::lumora_doc::replace_file_with(path, |_, file| file.write_all(png))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;

    use super::*;

    #[test]
    fn hits_precede_renders_with_bounded_lookahead() {
        let mut visits = Vec::new();
        let mut probes = Vec::new();
        let n = LOOKAHEAD * 2 + 1;
        visit_thumbnails(
            0..n,
            || true,
            |&i| {
                probes.push(i);
                (i % 3 != 0).then_some(i)
            },
            |i, image| {
                assert_eq!(image, (i % 3 != 0).then_some(i));
                visits.push(i);
            },
        );
        assert_eq!(probes, (0..n).collect::<Vec<_>>());
        let mut expected = probes;
        for group in expected.chunks_mut(LOOKAHEAD) {
            group.sort_by_key(|i| i % 3 == 0);
        }
        assert_eq!(visits, expected);
    }

    #[test]
    fn closing_cancels_pending_renders_and_future_probes() {
        for hit in [false, true] {
            let open = Cell::new(true);
            let mut probes = 0;
            let mut visits = Vec::new();
            visit_thumbnails(
                0..LOOKAHEAD * 3,
                || open.get(),
                |&i| {
                    probes += 1;
                    (hit && i == 1).then_some(i)
                },
                |i, _| {
                    visits.push(i);
                    open.set(false);
                },
            );
            assert_eq!(visits, [usize::from(hit)]);
            assert_eq!(probes, if hit { 2 } else { LOOKAHEAD });
        }
    }

    #[test]
    fn cache_replaces_stale_files_and_cleans_failed_publications() {
        let dir = crate::lumora_doc::temp_path_for(&std::env::temp_dir().join("history-thumbs"));
        let path = dir.join("Thumbnails").join("0123456789abcdef.png");
        write_thumbnail(&path, b"stale").unwrap();
        write_thumbnail(&path, b"complete").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"complete");
        let blocked = dir.join("Thumbnails");
        assert!(write_thumbnail(&blocked, b"discard").is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&blocked).unwrap().count(), 1);
        assert_eq!(fs::read(&path).unwrap(), b"complete");
        fs::remove_dir_all(dir).unwrap();
    }
}
