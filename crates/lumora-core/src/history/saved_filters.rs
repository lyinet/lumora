//! Named Capture History filters. Only explicit choices belong in settings.
//! Dates, results, page limits and selected paths are local to a window.

use serde::{Deserialize, Serialize};

use super::{Filter, HistoryTimeRange};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryFilters {
    pub filter: Filter,
    pub time_range: HistoryTimeRange,
    pub favorites_only: bool,
    pub tag_filter: Option<String>,
    pub text_only: bool,
    pub query: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedHistoryFilter {
    pub name: String,
    pub filters: HistoryFilters,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<SavedHistoryFilter>")]
pub struct SavedHistoryFilters(Vec<SavedHistoryFilter>);

// UI events and settings are logged with Debug. Keep user-entered names,
// tags and search terms out of those logs.
impl std::fmt::Debug for SavedHistoryFilters {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SavedHistoryFilters").field("count", &self.0.len()).finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterNameError {
    Empty,
    Duplicate,
    Missing,
}

impl From<Vec<SavedHistoryFilter>> for SavedHistoryFilters {
    fn from(entries: Vec<SavedHistoryFilter>) -> Self {
        // A hand-edited list can contain blank or duplicate names. Keep the
        // first valid entry without discarding unrelated preferences.
        let mut saved = Self::default();
        for entry in entries {
            let _ = saved.save(&entry.name, entry.filters);
        }
        saved
    }
}

impl SavedHistoryFilters {
    pub fn entries(&self) -> &[SavedHistoryFilter] {
        &self.0
    }

    fn checked_name(&self, name: &str, except: Option<usize>) -> Result<String, FilterNameError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(FilterNameError::Empty);
        }
        let key = name.to_lowercase();
        if self.0.iter().enumerate().any(|(i, entry)| Some(i) != except && entry.name.to_lowercase() == key) {
            return Err(FilterNameError::Duplicate);
        }
        Ok(name.to_owned())
    }

    pub fn save(&mut self, name: &str, mut filters: HistoryFilters) -> Result<(), FilterNameError> {
        let name = self.checked_name(name, None)?;
        filters.tag_filter = filters.tag_filter.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        self.0.push(SavedHistoryFilter { name, filters });
        Ok(())
    }

    pub fn rename(&mut self, index: usize, name: &str) -> Result<(), FilterNameError> {
        let name = self.checked_name(name, Some(index))?;
        self.0.get_mut(index).ok_or(FilterNameError::Missing)?.name = name;
        Ok(())
    }

    pub fn delete(&mut self, index: usize) -> bool {
        if index >= self.0.len() {
            return false;
        }
        self.0.remove(index);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{FileMeta, HistoryItem, HistorySearch, ItemKind};
    use std::rc::Rc;

    const NOW: u64 = 1_800_000_000;
    const DAY: u64 = 86_400;

    fn midnight(t: u64) -> u64 {
        t.saturating_sub((t + 19_800) % DAY)
    }

    fn captures() -> Rc<Vec<HistoryItem>> {
        let meta = FileMeta { len: 10, created: NOW, modified: NOW };
        let mut base = HistoryItem::new("example.png".into(), ItemKind::Screenshot, meta);
        base.ocr_text = Some("Plan for 截图".into());
        base.tags.insert("review".into());
        base.favorite = true;
        let mut rows: Vec<_> = (0..125)
            .map(|i| {
                let mut item = base.clone();
                item.path = format!("shot-{i}.png").into();
                item
            })
            .collect();
        rows[0].created_at = midnight(NOW) - 6 * DAY;
        for i in 0..6 {
            let mut item = base.clone();
            item.path = format!("Plan 截图 {i}.png").into();
            match i {
                0 => item.kind = ItemKind::Document,
                1 => item.created_at = midnight(NOW) - 6 * DAY - 1,
                2 => item.favorite = false,
                3 => item.tags.clear(),
                4 => item.ocr_text = None,
                _ => item.ocr_text = Some("Plan".into()),
            }
            rows.push(item);
        }
        Rc::new(rows)
    }

    fn manual(search: &mut HistorySearch, filters: &HistoryFilters) {
        search.set_filter(filters.filter);
        search.set_time_range(filters.time_range, NOW, midnight);
        search.set_favorites_only(filters.favorites_only);
        search.set_tag_filter(filters.tag_filter.as_deref());
        search.set_text_only(filters.text_only);
        search.set_query(&filters.query);
    }

    #[test]
    fn names_are_trimmed_and_rejected_edits_are_atomic() {
        let mut saved = SavedHistoryFilters::default();
        let filters = HistoryFilters::default();
        assert_eq!(saved.save(" \t　", filters.clone()), Err(FilterNameError::Empty));
        saved.save("  Review  ", filters.clone()).unwrap();
        saved.save("计划", filters.clone()).unwrap();
        let original = saved.clone();
        assert_eq!(saved.entries()[0].name, "Review");
        assert_eq!(saved.save(" review ", filters), Err(FilterNameError::Duplicate));
        assert_eq!(saved.rename(0, " "), Err(FilterNameError::Empty));
        assert_eq!(saved.rename(1, "REVIEW"), Err(FilterNameError::Duplicate));
        assert_eq!(saved.rename(2, "Missing"), Err(FilterNameError::Missing));
        assert!(!saved.delete(2));
        assert_eq!(saved, original);
        saved.rename(0, " REVIEW ").unwrap();
        assert_eq!(saved.entries()[0].name, "REVIEW");
    }

    #[test]
    fn saved_history_filters_restore_six_controls_and_all_pages_after_reload() {
        let items = captures();
        let mut search = HistorySearch::new(items.clone(), Filter::All, "");
        let filters = HistoryFilters {
            filter: Filter::Screenshots,
            time_range: HistoryTimeRange::Last7Days,
            favorites_only: true,
            tag_filter: Some("review".into()),
            text_only: true,
            query: "  PlAn   截图 ".into(),
        };
        manual(&mut search, &filters);
        assert_eq!(search.len(), 125);
        assert_eq!(search.filters(), &filters);
        let mut saved = SavedHistoryFilters::default();
        saved.save("My filter", search.filters().clone()).unwrap();
        saved.save("Other", HistoryFilters::default()).unwrap();
        saved.rename(0, "本周").unwrap();
        search.reset_filters();
        assert_eq!(search.len(), 131);

        let bytes = serde_json::to_vec(&saved).unwrap();
        let mut restored: SavedHistoryFilters = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.entries()[0].name, "本周");
        assert_eq!(restored.entries()[0].filters, filters);
        let mut applied = HistorySearch::new(items, Filter::All, "");
        applied.set_all_selected(true);
        search.set_all_selected(true);
        manual(&mut search, &filters);
        applied.apply_filters(&restored.entries()[0].filters, NOW, midnight);
        assert_eq!(applied.filters(), search.filters());
        assert!(applied.iter().eq(search.iter()));
        assert_eq!(applied.len(), 125);
        assert_eq!(applied.selected(), search.selected());
        assert!(applied.selected().is_empty());
        applied.set_all_selected(true);
        assert_eq!(applied.selected().len(), 125);
        assert!(restored.delete(0));
        let remaining: SavedHistoryFilters = serde_json::from_slice(&serde_json::to_vec(&restored).unwrap()).unwrap();
        assert_eq!(remaining.entries(), &saved.entries()[1..]);
        assert_eq!(applied.len(), 125);
    }

    #[test]
    fn relative_dates_recompute_and_selection_matches_manual_edits() {
        let rows = captures();
        let mut applied = HistorySearch::new(rows.clone(), Filter::All, "plan");
        let mut reference = HistorySearch::new(rows, Filter::All, "plan");
        applied.set_all_selected(true);
        reference.set_all_selected(true);
        let mut filters = HistoryFilters { query: " PLAN  ".into(), ..HistoryFilters::default() };
        for range in [HistoryTimeRange::Today, HistoryTimeRange::All, HistoryTimeRange::Last7Days] {
            filters.time_range = range;
            manual(&mut reference, &filters);
            applied.apply_filters(&filters, NOW, midnight);
            assert!(applied.iter().eq(reference.iter()));
            assert_eq!(applied.selected(), reference.selected());
            assert_eq!(applied.selected().len(), 129);
            assert_eq!(applied.filters(), &filters);
        }
        applied.apply_filters(&filters, NOW + DAY, midnight);
        reference.set_time_range(filters.time_range, NOW + DAY, midnight);
        assert_eq!(applied.len(), 129);
        assert!(applied.iter().eq(reference.iter()));
        assert_eq!(applied.selected(), reference.selected());
        filters.tag_filter = Some("gone".into());
        applied.apply_filters(&filters, NOW + DAY, midnight);
        assert!(applied.is_empty());
        assert!(applied.selected().is_empty());
        assert!(applied.tag_options().contains(&"gone".to_owned()));
        assert!(applied.reset_filters());
        assert_eq!(applied.filters(), &HistoryFilters::default());
        assert_eq!(applied.len(), 131);
    }

    #[test]
    fn every_non_time_change_clears_selection_even_for_unchanged_hits() {
        let items = captures();
        for filters in [
            HistoryFilters { filter: Filter::Screenshots, ..Default::default() },
            HistoryFilters { favorites_only: true, ..Default::default() },
            HistoryFilters { tag_filter: Some("review".into()), ..Default::default() },
            HistoryFilters { text_only: true, ..Default::default() },
            HistoryFilters { query: "plan".into(), ..Default::default() },
        ] {
            let rows = Rc::new(vec![items[0].clone()]);
            let mut applied = HistorySearch::new(rows.clone(), Filter::All, "");
            let mut reference = HistorySearch::new(rows, Filter::All, "");
            applied.set_selected(0, true);
            reference.set_selected(0, true);
            manual(&mut reference, &filters);
            applied.apply_filters(&filters, NOW, midnight);
            assert_eq!(applied.len(), 1);
            assert_eq!(applied.selected(), reference.selected());
            assert!(applied.selected().is_empty());

            // Reapplying those same controls does not change the match.
            applied.set_selected(0, true);
            reference.set_selected(0, true);
            manual(&mut reference, &filters);
            applied.apply_filters(&filters, NOW, midnight);
            assert_eq!(applied.selected(), reference.selected());
            assert_eq!(applied.selected().len(), 1);
        }
    }

    #[test]
    fn debug_events_omit_names_tags_and_search_text() {
        let mut saved = SavedHistoryFilters::default();
        let filters = HistoryFilters { query: "draft".into(), tag_filter: Some("review".into()), ..Default::default() };
        saved.save("example", filters).unwrap();
        let debug = format!("{saved:?}");
        assert!(!debug.contains("draft") && !debug.contains("review") && !debug.contains("example"));
    }

    #[test]
    fn applying_before_loading_preserves_spelling_across_snapshot_and_reset() {
        let mut search = HistorySearch::default();
        let filters = HistoryFilters { text_only: true, query: "plan".into(), ..Default::default() };
        search.apply_filters(&filters, NOW, midnight);
        assert!(search.replace_items(captures(), 120));
        assert_eq!(search.len(), 130);
        search.set_selected(0, true);
        assert!(!search.set_query("  PLAN "));
        assert_eq!(search.filters().query, "  PLAN ");
        assert_eq!(search.selected().len(), 1);
        search.replace_items(captures(), 120);
        assert_eq!(search.filters().query, "  PLAN ");
        assert_eq!(search.selected().len(), 1);
        assert!(search.reset_filters());
        assert_eq!(search.filters(), &HistoryFilters::default());
    }

    #[test]
    fn hand_edited_list_keeps_first_valid_name_and_defaults_missing_controls() {
        let saved: SavedHistoryFilters = serde_json::from_str(
            r#"[
            {"name":"  ", "filters":{}},
            {"name":" First ", "filters":{"query":"one","tag_filter":" "}},
            {"name":"first", "filters":{"query":"two"}}
        ]"#,
        )
        .unwrap();
        assert_eq!(saved.entries().len(), 1);
        assert_eq!(saved.entries()[0].name, "First");
        assert_eq!(saved.entries()[0].filters, HistoryFilters { query: "one".into(), ..Default::default() });
    }
}
