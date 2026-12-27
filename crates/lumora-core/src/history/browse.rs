//! Main-thread history state. The window and the app share one immutable
//! snapshot. Search results store positions, never copies of OCR text.
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use super::{query_terms, Filter, HistoryItem};

#[derive(Default)]
pub struct HistorySearch {
    items: Rc<Vec<HistoryItem>>,
    filter: Filter,
    terms: Vec<String>,
    hits: Vec<usize>,
    // A primary path identifies one capture in HistoryIndex. Only hits can
    // enter this set, including hits beyond the last materialised page.
    selected: HashSet<PathBuf>,
    // One key per grid slot, tagged with the item index in this snapshot.
    // Size is bounded by the largest displayed prefix, even across searches.
    thumbnail_keys: RefCell<Vec<Option<(usize, String)>>>,
}

impl HistorySearch {
    pub fn new(items: Rc<Vec<HistoryItem>>, filter: Filter, query: &str) -> Self {
        let mut search = Self { items, filter, terms: query_terms(query), ..Self::default() };
        search.rescan();
        search
    }

    fn rescan(&mut self) {
        self.hits.clear();
        if self.filter == Filter::All && self.terms.is_empty() {
            self.hits.extend(0..self.items.len());
            return;
        }
        self.hits.extend(
            self.items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| (self.filter.accepts(item) && item.contains_terms(&self.terms)).then_some(i)),
        );
    }

    pub fn len(&self) -> usize {
        self.hits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &HistoryItem> {
        self.hits.iter().map(|&i| &self.items[i])
    }

    /// Resolve a grid position in result order, independent of the current page.
    pub fn get(&self, index: usize) -> Option<&HistoryItem> {
        self.hits.get(index).map(|&i| &self.items[i])
    }

    pub fn selected(&self) -> &HashSet<PathBuf> {
        &self.selected
    }

    /// Selection is always a subset of the results. Avoid walking the entire
    /// prefix on every Space press near the end of a large selection.
    pub fn all_selected(&self) -> bool {
        !self.is_empty() && self.selected.len() == self.len()
    }

    pub fn set_selected(&mut self, index: usize, selected: bool) {
        let Some(&i) = self.hits.get(index) else { return };
        let path = &self.items[i].path;
        if selected {
            self.selected.insert(path.clone());
        } else {
            self.selected.remove(path);
        }
    }

    pub fn set_all_selected(&mut self, selected: bool) {
        if !selected {
            self.selected.clear();
        } else if !self.all_selected() {
            self.selected.extend(self.hits.iter().map(|&i| self.items[i].path.clone()));
        }
    }

    /// Resolve keys lazily for the displayed prefix, avoiding repeated
    /// hashing of paths and hex formatting on every grid rebuild.
    pub fn thumbnail_rows(&self, limit: usize) -> impl ExactSizeIterator<Item = (&HistoryItem, String)> {
        let shown = self.hits.len().min(limit);
        if self.thumbnail_keys.borrow().len() < shown {
            self.thumbnail_keys.borrow_mut().resize_with(shown, || None);
        }
        self.hits[..shown].iter().enumerate().map(|(slot, &i)| {
            let item = &self.items[i];
            let mut keys = self.thumbnail_keys.borrow_mut();
            if let Some((index, key)) = &keys[slot] {
                if *index == i {
                    return (item, key.clone());
                }
            }
            let key = item.thumb_key();
            keys[slot] = Some((i, key.clone()));
            (item, key)
        })
    }

    pub fn has_items(&self) -> bool {
        !self.items.is_empty()
    }

    pub fn has_query(&self) -> bool {
        !self.terms.is_empty()
    }

    pub fn set_filter(&mut self, filter: Filter) {
        if self.filter != filter {
            self.selected.clear();
            self.filter = filter;
            self.rescan();
        }
    }

    /// Return false if the same cells and empty-state message still apply.
    pub fn set_query(&mut self, query: &str) -> bool {
        let next = query_terms(query);
        if self.terms == next {
            return false;
        }
        self.selected.clear();
        let empty_message_changed = self.is_empty() && self.terms.is_empty() != next.is_empty();

        // Only narrow when the *lowercased* terms prove every new match
        // was an old match. Appending to Greek text can change a final sigma.
        let common = self.terms.iter().zip(&next).take_while(|(a, b)| a == b).count();
        let narrows = common == self.terms.len()
            || (common + 1 == self.terms.len() && next.get(common).is_some_and(|t| t.starts_with(&self.terms[common])));
        self.terms = next;
        if !narrows {
            self.rescan();
            return true;
        }

        let count = self.len();
        let remaining = &self.terms[common..];
        self.hits.retain(|&i| self.items[i].contains_terms(remaining));
        // Retain preserves order. An unchanged count proves no row moved.
        empty_message_changed || self.len() != count
    }

    /// Replace the snapshot even when the displayed cells can be reused.
    /// Return true when their content, order, count or empty state may differ.
    pub fn replace_items(&mut self, items: Rc<Vec<HistoryItem>>, limit: usize) -> bool {
        let mut next = Self { items, filter: self.filter, terms: std::mem::take(&mut self.terms), ..Self::default() };
        next.rescan();
        let changed = self.hits.is_empty()
            || self.hits.len() != next.hits.len()
            || self.iter().zip(next.iter()).take(limit).any(|(a, b)| !same_cell(a, b));
        // Preserve selection by identity, even if an OCR refresh moves an
        // item to another page. Don't copy paths for unselected captures.
        if !self.selected.is_empty() {
            next.selected.reserve(self.selected.len().min(next.len()));
            for &i in &next.hits {
                if let Some(path) = self.selected.take(&next.items[i].path) {
                    next.selected.insert(path);
                    if self.selected.is_empty() {
                        break;
                    }
                }
            }
        }
        *self = next;
        changed
    }
}

// The OCR backfill changes searchable text, but no label or button shows it.
fn same_cell(a: &HistoryItem, b: &HistoryItem) -> bool {
    a.path.as_os_str() == b.path.as_os_str()
        && a.kind == b.kind
        && a.document == b.document
        && a.created_at == b.created_at
        && a.modified_at == b.modified_at
        && a.size_bytes == b.size_bytes
        && a.dimensions() == b.dimensions()
}

/// Decoded thumbnails shared across window opens. A miss at capacity
/// evicts one least-recently-used image, preserving the rest of the page.
pub struct ThumbnailCache<T> {
    images: HashMap<String, (T, u64)>,
    clock: u64,
}

impl<T> Default for ThumbnailCache<T> {
    fn default() -> Self {
        Self { images: HashMap::new(), clock: 0 }
    }
}

impl<T> ThumbnailCache<T> {
    pub const CAPACITY: usize = 600;

    pub fn get(&mut self, key: &str) -> Option<&T> {
        let (image, used) = self.images.get_mut(key)?;
        self.clock += 1;
        *used = self.clock;
        Some(image)
    }

    pub fn insert(&mut self, key: String, image: T) {
        self.clock += 1;
        self.images.insert(key, (image, self.clock));
        // Scan only on overflow, off the hit path. The bound is small
        // compared to decoding even one missing thumbnail.
        if self.images.len() > Self::CAPACITY {
            if let Some((oldest, _)) = self.images.iter().min_by_key(|(_, (_, used))| *used) {
                let oldest = oldest.clone();
                self.images.remove(&oldest);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{matching_items, FileMeta, ItemKind};

    fn sample() -> Vec<HistoryItem> {
        let meta = FileMeta { len: 32, created: 123, modified: 124 };
        let mut shot = HistoryItem::new("ExAmPle.png".into(), ItemKind::Screenshot, meta);
        shot.document = Some("计划.lumora".into());
        shot.ocr_text = Some("ΟΜΟΣΑ need İstanbul 截图".into());
        let mut orphan = HistoryItem::new("历史.lumora".into(), ItemKind::Document, meta);
        orphan.ocr_text = Some("needle ΟΜΟΣ example".into());
        let movie = HistoryItem::new("Needle.MOV".into(), ItemKind::Recording, meta);
        vec![shot, orphan, movie]
    }

    #[test]
    fn selection_is_bounded_by_the_filtered_results() {
        let mut search = HistorySearch::default();
        search.set_all_selected(true);
        assert!(!search.all_selected());
        search.replace_items(Rc::new(sample()), 1);
        search.set_selected(usize::MAX, true);
        assert!(search.selected().is_empty());
        search.set_all_selected(true);
        assert_eq!(search.selected().len(), 3);
        assert!(search.all_selected());
        search.set_selected(2, false);
        assert!(!search.all_selected());
        search.set_selected(2, true);
        search.set_selected(2, true);
        assert!(search.all_selected());
        search.set_query("mov");
        assert!(search.selected().is_empty());
        search.set_selected(0, true);
        assert!(search.selected().contains(&sample()[2].path));
        assert!(search.all_selected());
        search.set_query("MOV ");
        assert!(search.all_selected());
        search.set_filter(Filter::ALL[1]);
        assert!(search.selected().is_empty());
        assert!(search.get(0).is_none());
    }

    #[test]
    fn snapshot_reconciles_selection_even_outside_the_displayed_prefix() {
        let mut search = HistorySearch::new(Rc::new(sample()), Filter::All, "");
        search.set_selected(1, true);
        let mut items = sample();
        items.swap(1, 2);
        assert!(!search.replace_items(Rc::new(items.clone()), 1));
        assert!(search.selected().contains(&search.get(2).unwrap().path));
        items[2].path = "different.lumora".into();
        assert!(!search.replace_items(Rc::new(items), 1));
        assert!(search.selected().is_empty());
        search.set_all_selected(true);
        search.set_all_selected(false);
        assert!(search.selected().is_empty());
    }

    #[test]
    fn thumbnail_keys_are_lazy_and_follow_snapshot_positions() {
        let mut search = HistorySearch::new(Rc::new(sample()), Filter::All, "");
        assert!(search.thumbnail_rows(1).next().is_some());
        assert_eq!(search.thumbnail_keys.borrow().len(), 1);
        search.set_query("MOV");
        for (item, key) in search.thumbnail_rows(3) {
            assert_eq!(key, item.thumb_key());
        }
        assert_eq!(search.thumbnail_keys.borrow().len(), 1);
        let mut next = sample();
        next.reverse();
        next[0].size_bytes += 1;
        search.replace_items(Rc::new(next), 1);
        assert!(search.thumbnail_keys.borrow().is_empty());
        search.set_query("");
        for (item, key) in search.thumbnail_rows(3) {
            assert_eq!(key, item.thumb_key());
        }
    }

    #[test]
    fn typing_deletion_and_filters_match_a_full_scan() {
        let items = Rc::new(sample());
        let mut search = HistorySearch::default();
        assert!(search.replace_items(items.clone(), 1));
        for filter in Filter::ALL.into_iter().chain([Filter::All]) {
            search.set_filter(filter);
            for q in [
                "",
                "N",
                "need",
                "NEED  ",
                "needl",
                "needle mo",
                "needle MOV",
                "need",
                "need ex",
                "need example",
                "example need",
                "example 计划",
                "计划 i\u{307}st",
                "截图",
                "ΟΜΟΣ",
                "ΟΜΟΣΑ",
                "ομος",
                "zz",
                "zz a",
                " ",
            ] {
                search.set_query(q);
                assert!(search.iter().eq(matching_items(&items, filter, q)), "{filter:?} {q:?}");
                assert_eq!(search.has_query(), !q.trim().is_empty());
                for found in search.iter() {
                    assert!(items.iter().any(|item| std::ptr::eq(item, found)));
                }
            }
        }
        search.set_query("need");
        for filter in Filter::ALL {
            search.set_filter(filter);
            assert!(search.iter().eq(matching_items(&items, filter, "need")));
        }
    }

    #[test]
    fn unchanged_results_can_reuse_cells_but_empty_messages_must_update() {
        let mut search = HistorySearch::new(Rc::new(sample()), Filter::All, "");
        assert!(!search.set_query("need"));
        assert!(search.set_query("needl"));
        assert!(!search.set_query("needle"));
        assert!(!search.set_query("  NEEDLE "));
        assert!(search.set_query("needle missing"));
        assert!(!search.set_query("needle missing more"));
        assert!(search.set_query(""));
        let mut empty = HistorySearch::default();
        assert!(empty.set_query("abc"));
        assert!(empty.set_query(""));
    }

    #[test]
    fn refresh_keeps_only_unchanged_cells_and_replaces_offscreen_results() {
        let mut items = sample();
        let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "");
        items[0].ocr_text = Some("updated".into());
        items.swap(1, 2);
        assert!(!search.replace_items(Rc::new(items.clone()), 1));
        assert!(search.iter().eq(items.iter()));
        search.set_query("updated");
        assert_eq!(search.iter().len(), 1);
        items[0].ocr_text = None;
        items[1].ocr_text = Some("updated".into());
        assert!(search.replace_items(Rc::new(items.clone()), 1));
        assert_eq!(search.iter().next(), Some(&items[1]));
        items[1].ocr_text = None;
        assert!(search.replace_items(Rc::new(items), 1));
        assert_eq!(search.iter().len(), 0);
        assert!(search.has_items());
        assert!(search.replace_items(Rc::default(), 1));
        assert!(!search.has_items());
    }

    #[test]
    fn refresh_invalidates_changed_keys_labels_and_actions() {
        let items = sample();
        for change in 0..8 {
            let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "");
            let mut next = items.clone();
            let a = &mut next[0];
            match change {
                0 => a.modified_at += 1,
                1 => a.size_bytes += 1,
                2 => a.created_at += 1,
                3 => a.path = "./ExAmPle.png".into(),
                4 => a.document = None,
                5 => a.kind = ItemKind::Recording,
                6 => {
                    a.width_px = Some(20);
                    a.height_px = Some(30);
                }
                _ => {
                    next.pop();
                }
            }
            assert!(search.replace_items(Rc::new(next), 1), "{change}");
        }
    }

    #[test]
    fn overflow_preserves_the_revisited_page_and_evicts_only_the_oldest() {
        let mut cache = ThumbnailCache::default();
        let cap = ThumbnailCache::<usize>::CAPACITY;
        for i in 0..cap {
            cache.insert(i.to_string(), i);
        }
        for i in 0..120 {
            assert_eq!(cache.get(&i.to_string()), Some(&i));
        }
        for i in cap..cap + 120 {
            cache.insert(i.to_string(), i);
        }
        assert_eq!(cache.images.len(), cap);
        for i in 0..cap + 120 {
            assert_eq!(cache.get(&i.to_string()), (!(120..240).contains(&i)).then_some(&i));
        }
        cache.insert("0".to_owned(), cap);
        assert_eq!(cache.get("0"), Some(&cap));
        assert_eq!(cache.images.len(), cap);
    }
}
