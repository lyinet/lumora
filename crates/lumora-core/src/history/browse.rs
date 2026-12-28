//! Main-thread history state. The window and the app share one snapshot.
//! Search results store positions, never copies of OCR text.
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use super::{query_terms, Filter, HistoryItem, OcrPatch};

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

    /// With no query, adding OCR text cannot change membership, order,
    /// selection or visible cells. A modal dialog can pin an older snapshot.
    pub fn can_patch_ocr(&self, snapshot: &Rc<Vec<HistoryItem>>) -> bool {
        !self.has_query()
            && Rc::ptr_eq(&self.items, snapshot)
            && Rc::strong_count(snapshot) == 2
            && Rc::weak_count(snapshot) == 0
    }

    /// Called only for a matching index revision. On failure the caller
    /// must fetch a full snapshot off the main thread.
    pub fn try_patch_ocr(&mut self, snapshot: &mut Rc<Vec<HistoryItem>>, patch: OcrPatch) -> bool {
        if !self.can_patch_ocr(snapshot)
            || patch.0.iter().any(|(position, source, _)| snapshot.get(*position) != Some(source))
        {
            return false;
        }
        // Drop the app's reference for the duration of this synchronous
        // update. Never clone the history on the main thread.
        *snapshot = Rc::default();
        let items = Rc::get_mut(&mut self.items).unwrap();
        for (position, _, text) in patch.0 {
            items[position].ocr_text = Some(text);
        }
        *snapshot = self.items.clone();
        true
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
        if Rc::ptr_eq(&self.items, &items) && !self.is_empty() {
            return false;
        }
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
    by_key: HashMap<String, usize>,
    // A circular list in LRU order. Indices stay valid when the Vec grows.
    slots: Vec<Slot<T>>,
    oldest: usize,
}

struct Slot<T> {
    key: String,
    image: T,
    prev: usize,
    next: usize,
}

impl<T> Default for ThumbnailCache<T> {
    fn default() -> Self {
        Self { by_key: HashMap::new(), slots: Vec::new(), oldest: 0 }
    }
}

impl<T> ThumbnailCache<T> {
    pub const CAPACITY: usize = 600;

    pub fn get(&mut self, key: &str) -> Option<&T> {
        let &i = self.by_key.get(key)?;
        self.touch(i);
        Some(&self.slots[i].image)
    }

    // Move a hit to the back, immediately before the oldest entry.
    fn touch(&mut self, i: usize) {
        let next = self.slots[i].next;
        if i == self.oldest {
            self.oldest = next;
        } else if next != self.oldest {
            let prev = self.slots[i].prev;
            self.slots[prev].next = next;
            self.slots[next].prev = prev;
            self.append(i);
        }
    }

    fn append(&mut self, i: usize) {
        let last = self.slots[self.oldest].prev;
        self.slots[last].next = i;
        self.slots[i].prev = last;
        self.slots[i].next = self.oldest;
        self.slots[self.oldest].prev = i;
    }

    pub fn insert(&mut self, key: String, image: T) {
        if let Some(&i) = self.by_key.get(&key) {
            self.slots[i].image = image;
            self.touch(i);
        } else if self.slots.len() == Self::CAPACITY {
            // Reuse the front slot and its key buffer. Rotating the head
            // makes it the newest entry without relinking any neighbours.
            let slot = &mut self.slots[self.oldest];
            self.by_key.remove(&slot.key);
            slot.key.clone_from(&key);
            slot.image = image;
            self.by_key.insert(key, self.oldest);
            self.oldest = slot.next;
        } else {
            let i = self.slots.len();
            // Grow by one history page without doubling past the cache limit.
            if i == self.slots.capacity() {
                let page = 120.min(Self::CAPACITY - i);
                self.slots.reserve_exact(page);
                self.by_key.reserve(page);
            }
            self.slots.push(Slot { key: key.clone(), image, prev: i, next: i });
            if i != 0 {
                self.append(i);
            }
            self.by_key.insert(key, i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{matching_items, FileMeta, HistoryIndex, ItemKind};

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

    fn pending() -> HistoryIndex {
        let mut items = sample();
        for item in &mut items {
            item.ocr_text = None;
        }
        HistoryIndex { items, ..HistoryIndex::default() }
    }

    fn results(index: &HistoryIndex) -> Vec<(usize, HistoryItem, String)> {
        vec![(0, index.items[0].clone(), "  已完成 ready  ".into()), (1, index.items[1].clone(), "   ".into())]
    }

    #[test]
    fn ocr_patch_keeps_storage_selection_and_thumbnails_across_filters() {
        for filter in Filter::ALL {
            let mut idx = pending();
            let mut snapshot = Rc::new(idx.items.clone());
            let mut search = HistorySearch::new(snapshot.clone(), filter, " ");
            search.set_all_selected(true);
            let selected = search.selected().clone();
            let keys = search.thumbnail_rows(3).map(|(_, key)| key).collect::<Vec<_>>();
            let ptr = snapshot.as_ptr();
            let (changed, patch) = idx.backfill_ocr_batch(results(&idx), search.can_patch_ocr(&snapshot));
            assert!(changed);
            assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
            assert!(!search.replace_items(snapshot.clone(), 3));
            assert_eq!(ptr, snapshot.as_ptr());
            assert!(Rc::ptr_eq(&search.items, &snapshot));
            assert_eq!(*snapshot, idx.items);
            assert_eq!(snapshot[0].ocr_text.as_deref(), Some("已完成 ready"));
            assert_eq!(snapshot[1].ocr_text.as_deref(), Some(""));
            assert_eq!(search.selected(), &selected);
            assert!(search.thumbnail_rows(3).map(|(_, key)| key).eq(keys));
            search.set_filter(Filter::All);
            search.set_query("完成 READY");
            assert!(search.iter().eq(&idx.items[..1]));
        }
    }

    #[test]
    fn ocr_patch_uses_the_persisted_unicode_excerpt() {
        let mut idx = pending();
        let mut snapshot = Rc::new(idx.items.clone());
        let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "");
        let mut batch = results(&idx);
        let expected = "圖".repeat(crate::history::OCR_TEXT_MAX_CHARS);
        batch[0].2 = format!("  {expected}extra");
        let (_, patch) = idx.backfill_ocr_batch(batch, true);
        assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
        assert_eq!(snapshot[0].ocr_text.as_ref(), Some(&expected));
        assert_eq!(*snapshot, idx.items);
        let (changed, patch) = idx.backfill_ocr_batch(results(&idx), true);
        assert!(!changed && patch.is_none());
    }

    #[test]
    fn ocr_patch_is_atomic_when_the_window_changes_during_recognition() {
        for case in ["query", "dialog", "weak", "other", "stale", "missing"] {
            let mut idx = pending();
            let mut rows = idx.items.clone();
            if case == "stale" {
                rows[1].modified_at += 1;
            } else if case == "missing" {
                rows.truncate(1);
            }
            let mut snapshot = Rc::new(rows.clone());
            let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "");
            let (_, patch) = idx.backfill_ocr_batch(results(&idx), true);
            let pinned = (case == "dialog").then(|| snapshot.clone());
            let weak = (case == "weak").then(|| Rc::downgrade(&snapshot));
            if case == "query" {
                search.set_query("ready");
            } else if case == "other" {
                search.replace_items(Rc::new(rows.clone()), 1);
            }
            assert!(!search.try_patch_ocr(&mut snapshot, patch.unwrap()), "{case}");
            assert_eq!(*snapshot, rows);
            assert_eq!(*search.items, rows);
            search.replace_items(Rc::new(idx.items.clone()), 1);
            if case == "query" {
                assert!(search.iter().eq(&idx.items[..1]));
            }
            drop((pinned, weak));
        }
    }

    #[test]
    fn ocr_batch_falls_back_without_discarding_valid_results() {
        for case in ["revision", "reordered", "replaced", "newer", "deleted", "metadata"] {
            let mut idx = pending();
            let batch = results(&idx);
            match case {
                "reordered" => idx.items.swap(0, 1),
                "replaced" => idx.items[1].size_bytes += 1,
                "newer" => idx.items[1].ocr_text = Some("later".into()),
                "deleted" => {
                    idx.items.remove(1);
                }
                "metadata" => idx.items[0].width_px = Some(42),
                _ => {}
            }
            let mut oracle = idx.clone();
            for (position, item, text) in batch.clone() {
                oracle.backfill_ocr(position, &item, text);
            }
            let (changed, patch) = idx.backfill_ocr_batch(batch, case != "revision");
            assert!(changed && patch.is_none(), "{case}");
            assert_eq!(idx, oracle);
            assert!(!idx.backfill_ocr_batch(Vec::new(), true).0);
        }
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
    fn recency_matches_a_queue_across_hits_misses_and_replacements() {
        use std::collections::VecDeque;

        let mut cache = ThumbnailCache::default();
        let cap = ThumbnailCache::<usize>::CAPACITY;
        let mut expected = VecDeque::new();
        let keys: Vec<_> = (0..cap * 2).map(|i| format!("{i:016x}")).collect();
        let mut state = 42_u32;
        for step in 0..cap * 12 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let i = if step < cap { step } else { (state >> 8) as usize % keys.len() };
            let old = expected.iter().position(|&(id, _)| id == i).and_then(|pos| expected.remove(pos));
            if step >= cap && step % 3 == 0 {
                assert_eq!(cache.get(&keys[i]), old.as_ref().map(|(_, image)| image));
                if let Some(hit) = old {
                    expected.push_back(hit);
                }
            } else {
                cache.insert(keys[i].clone(), step);
                expected.push_back((i, step));
                if expected.len() > cap {
                    expected.pop_front();
                }
            }
            assert_eq!(cache.by_key.len(), expected.len());
            assert_eq!(cache.slots.len(), expected.len());
            if step % 97 == 0 || step + 1 == cap * 12 {
                let mut slot = cache.oldest;
                for &(id, image) in &expected {
                    let entry = &cache.slots[slot];
                    assert_eq!(entry.key, keys[id]);
                    assert_eq!(cache.by_key[&entry.key], slot);
                    assert_eq!(entry.image, image);
                    assert_eq!(cache.slots[entry.next].prev, slot);
                    slot = entry.next;
                }
                assert_eq!(slot, cache.oldest);
            }
        }
    }

    #[test]
    fn replacing_and_evicting_release_only_the_displaced_image() {
        let mut cache = ThumbnailCache::default();
        let old = Rc::new(0);
        let replacement = Rc::new(1);
        cache.insert("first".into(), old.clone());
        assert_eq!(cache.get("first"), Some(&old));
        cache.insert("first".into(), replacement.clone());
        assert_eq!(Rc::strong_count(&old), 1);
        for i in 1..ThumbnailCache::<Rc<usize>>::CAPACITY {
            cache.insert(i.to_string(), Rc::new(i));
        }
        assert_eq!(Rc::strong_count(&replacement), 2);
        cache.insert("new".into(), Rc::new(2));
        assert_eq!(Rc::strong_count(&replacement), 1);
        assert_eq!(cache.get("first"), None);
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
        assert_eq!(cache.by_key.len(), cap);
        for i in 0..cap + 120 {
            assert_eq!(cache.get(&i.to_string()), (!(120..240).contains(&i)).then_some(&i));
        }
        cache.insert("0".to_owned(), cap);
        assert_eq!(cache.get("0"), Some(&cap));
        assert_eq!(cache.by_key.len(), cap);
    }
}
