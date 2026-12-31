//! Keyboard policy for Capture History, independent of AppKit.
use std::path::Path;

use lumora_core::history::HistorySearch;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    Find,
    Results,
    SelectAll(bool),
    Copy,
    CopyText,
    Reveal,
    Export,
}

/// Only called for Command without Control or Option. Match the layout's
/// character, not the physical position of a US letter key.
pub(crate) fn command(letter: &str, shift: bool, on_tile: bool, composing: bool) -> Option<Command> {
    if composing {
        return None;
    }
    if letter.eq_ignore_ascii_case("f") {
        return Some(if shift { Command::Results } else { Command::Find });
    }
    if !on_tile {
        return None;
    }
    if letter.eq_ignore_ascii_case("a") {
        return Some(Command::SelectAll(!shift));
    }
    if letter.eq_ignore_ascii_case("c") {
        return Some(if shift { Command::CopyText } else { Command::Copy });
    }
    if shift {
        return None;
    }
    match letter {
        "r" | "R" => Some(Command::Reveal),
        "e" | "E" => Some(Command::Export),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Key {
    Focus(usize),
    Toggle,
    Open,
    Consume,
}

/// Bare macOS virtual keys on a focused thumbnail. Left/right follow reading
/// order. Down may land in a short final row. End stays on the loaded pages.
pub(crate) fn key(code: u16, repeat: bool, index: usize, columns: usize, shown: usize, total: usize) -> Option<Key> {
    if index >= shown || shown > total || columns == 0 {
        return None;
    }
    let target = match code {
        123 => index.saturating_sub(1),
        124 => (index + 1).min(total - 1),
        126 => index.checked_sub(columns).unwrap_or(index),
        125 if index / columns < (total - 1) / columns => index.saturating_add(columns).min(total - 1),
        125 => index,
        115 => 0,
        119 => shown - 1,
        36 | 76 | 49 if repeat => return Some(Key::Consume),
        36 | 76 => return Some(Key::Open),
        49 => return Some(Key::Toggle),
        _ => return None,
    };
    Some(Key::Focus(target))
}

/// Keep focus on the same capture through a refresh. If it vanished or moved
/// outside the loaded pages, keep the nearest loaded position.
pub(crate) fn restore(search: &HistorySearch, limit: usize, old: usize, path: &Path) -> Option<usize> {
    let shown = search.len().min(limit);
    let last = shown.checked_sub(1)?;
    if old < shown && search.get(old)?.path == path {
        return Some(old);
    }
    Some(search.iter().take(shown).position(|item| item.path == path).unwrap_or(old.min(last)))
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use lumora_core::history::{FileMeta, Filter, HistoryIndex, HistoryItem, ItemKind};

    use super::*;

    #[test]
    fn leave_text_editing_menus_and_input_methods_alone() {
        for letter in ["a", "c", "r", "e", "w", "v", "z", ""] {
            assert_eq!(command(letter, false, false, false), None);
        }
        assert_eq!(command("f", false, false, false), Some(Command::Find));
        assert_eq!(command("F", true, false, false), Some(Command::Results));
        for shift in [false, true] {
            assert_eq!(command("f", shift, false, true), None);
            assert_eq!(command("a", shift, true, true), None);
            assert_eq!(command("a", shift, true, false), Some(Command::SelectAll(!shift)));
        }
        assert_eq!(command("C", false, true, false), Some(Command::Copy));
        assert_eq!(command("c", true, true, false), Some(Command::CopyText));
        assert_eq!(command("C", true, false, false), None);
        assert_eq!(command("C", true, true, true), None);
        for (letter, action) in [("e", Command::Export), ("r", Command::Reveal)] {
            assert_eq!(command(letter, false, true, false), Some(action));
            assert_eq!(command(letter, true, true, false), None);
        }
        assert_eq!(command("w", false, true, false), None);
    }

    #[test]
    fn arrows_preserve_column_and_cross_pages_only_when_needed() {
        let at = |code, i| key(code, true, i, 4, 120, 122);
        assert_eq!(at(123, 0), Some(Key::Focus(0)));
        assert_eq!(at(126, 2), Some(Key::Focus(2)));
        assert_eq!(at(126, 7), Some(Key::Focus(3)));
        assert_eq!(at(124, 3), Some(Key::Focus(4)));
        assert_eq!(at(124, 119), Some(Key::Focus(120)));
        assert_eq!(at(125, 119), Some(Key::Focus(121)));
        assert_eq!(at(119, 2), Some(Key::Focus(119)));
        assert_eq!(at(115, 80), Some(Key::Focus(0)));
        assert_eq!(key(125, false, 120, 4, 122, 122), Some(Key::Focus(120)));
        assert_eq!(key(124, false, 121, 4, 122, 122), Some(Key::Focus(121)));
        assert_eq!(key(124, false, 0, 1, 0, 0), None);
        assert_eq!(at(124, 120), None);
    }

    #[test]
    fn partial_rows_and_page_boundaries_never_skip_the_loaded_prefix() {
        for total in [1, 2, 119, 120, 121, 122, 239, 240, 241] {
            let shown = total.min(120);
            for columns in 1..=12 {
                for index in 0..shown {
                    for code in [123, 124, 125, 126, 115, 119] {
                        let Some(Key::Focus(next)) = key(code, false, index, columns, shown, total) else {
                            panic!("missing focus destination");
                        };
                        assert!(next < total);
                        if next >= shown {
                            assert!(matches!(code, 124 | 125));
                            assert!(next - index <= columns);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn only_navigation_repeats_and_unbound_keys_pass_through() {
        for (code, action) in [(36, Key::Open), (76, Key::Open), (49, Key::Toggle)] {
            assert_eq!(key(code, false, 0, 2, 1, 1), Some(action));
            assert_eq!(key(code, true, 0, 2, 1, 1), Some(Key::Consume));
        }
        for code in [48, 51, 53, 117] {
            assert_eq!(key(code, false, 0, 2, 1, 1), None);
        }
    }

    #[test]
    fn ocr_insertions_move_focus_with_the_original_capture() {
        let mut index = HistoryIndex::default();
        for name in ["a", "match-b", "c", "match-d"] {
            index.items.push(HistoryItem::new(name.into(), ItemKind::Screenshot, FileMeta::default()));
        }
        let mut snapshot = Rc::new(index.items.clone());
        let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "match");
        let batch = [0, 2].map(|i| (i, snapshot[i].clone(), "match".into())).into();
        let (_, patch) = index.backfill_ocr_batch(batch, search.can_patch_ocr(&snapshot));
        assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));

        let path = search.get_before_ocr(1).unwrap().path.clone();
        assert!(search.replace_items(snapshot.clone(), 4));
        assert_eq!(restore(&search, 4, 1, &path), Some(3));
        assert_eq!(restore(&search, 2, 1, &path), Some(1));
    }

    #[test]
    fn restore_by_path_or_clamp_without_loading_a_distant_page() {
        let items = ["new", "first", "last"].map(|name| {
            HistoryItem::new(name.into(), ItemKind::Screenshot, FileMeta { len: 0, modified: 0, created: 0 })
        });
        let search = HistorySearch::new(Rc::new(items.into()), Filter::All, "");
        assert_eq!(restore(&search, 3, 0, Path::new("first")), Some(1));
        assert_eq!(restore(&search, 3, 1, Path::new("first")), Some(1));
        assert_eq!(restore(&search, 2, 1, Path::new("last")), Some(1));
        assert_eq!(restore(&search, 3, 7, Path::new("gone")), Some(2));
        assert_eq!(restore(&HistorySearch::default(), 3, 0, Path::new("first")), None);
    }
}
