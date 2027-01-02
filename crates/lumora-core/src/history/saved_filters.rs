//! Named Capture History filters. Only explicit choices belong in settings.
//! Dates, results, page limits and selected paths are local to a window.

use serde::{Deserialize, Serialize};

use super::{Filter, HistoryOcrLength, HistoryStatus, HistoryTagStatus, HistoryTimeRange};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryFilters {
    pub filter: Filter,
    pub time_range: HistoryTimeRange,
    #[serde(skip_serializing_if = "HistoryStatus::is_all")]
    pub status: HistoryStatus,
    #[serde(skip_serializing_if = "HistoryTagStatus::is_all")]
    pub tag_status: HistoryTagStatus,
    #[serde(skip_serializing_if = "HistoryOcrLength::is_all")]
    pub ocr_length: HistoryOcrLength,
    pub favorites_only: bool,
    pub tag_filter: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub untagged_only: bool,
    pub text_only: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_text: bool,
    pub query: String,
}

impl HistoryFilters {
    /// Any quick filter row may hide candidates that still contribute to its counts.
    pub fn has_status_filter(&self) -> bool {
        !self.status.is_all() || !self.tag_status.is_all() || !self.ocr_length.is_all()
    }

    /// Keep old saved names literal, even "Untagged". A concrete name wins
    /// if a hand-edited preset requests both tag conditions.
    pub(super) fn normalized(mut self) -> Self {
        self.tag_filter = self.tag_filter.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        if self.tag_filter.is_some() {
            self.untagged_only = false;
        }
        // Preserve the original search scope in conflicting hand-edited presets.
        if self.text_only {
            self.no_text = false;
        }
        self
    }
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

    pub fn save(&mut self, name: &str, filters: HistoryFilters) -> Result<(), FilterNameError> {
        let name = self.checked_name(name, None)?;
        self.0.push(SavedHistoryFilter { name, filters: filters.normalized() });
        Ok(())
    }

    /// Keep the original name and menu position. A stale picker cannot append a new entry.
    pub fn update(&mut self, index: usize, filters: HistoryFilters) -> Result<(), FilterNameError> {
        self.0.get_mut(index).ok_or(FilterNameError::Missing)?.filters = filters.normalized();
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
    use crate::history::{FileMeta, HistoryDay, HistoryItem, HistorySearch, ItemKind};
    use std::rc::Rc;

    const NOW: u64 = 1_800_000_000;
    const DAY: u64 = 86_400;

    fn midnight(t: u64) -> HistoryDay {
        HistoryDay::fixed_offset(t, 19_800)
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
        rows[0].created_at = midnight(NOW).start - 6 * DAY;
        for i in 0..6 {
            let mut item = base.clone();
            item.path = format!("Plan 截图 {i}.png").into();
            match i {
                0 => item.kind = ItemKind::Document,
                1 => item.created_at = midnight(NOW).start - 6 * DAY - 1,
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
        search.set_status(filters.status);
        search.set_tag_status(filters.tag_status);
        search.set_ocr_length(filters.ocr_length);
        search.set_favorites_only(filters.favorites_only);
        search.set_tag_filter(filters.tag_filter.as_deref());
        search.set_untagged_only(filters.untagged_only);
        search.set_no_text(filters.no_text);
        search.set_text_only(filters.text_only);
        search.set_query(&filters.query);
    }

    #[test]
    fn saved_filter_update_preserves_names_and_order_after_reload() {
        let mut saved = SavedHistoryFilters::default();
        saved.save("Keep", HistoryFilters::default()).unwrap();
        saved.save("每周", HistoryFilters::default()).unwrap();
        let filters = HistoryFilters {
            filter: Filter::Screenshots,
            query: " Plan  截图 ".into(),
            tag_filter: Some("review".into()),
            time_range: HistoryTimeRange::Last7Days,
            favorites_only: true,
            text_only: true,
            ..Default::default()
        };
        let original = saved.clone();
        assert_eq!(saved.update(2, filters.clone()), Err(FilterNameError::Missing));
        assert_eq!(saved, original);
        saved.update(1, filters.clone()).unwrap();
        let file = std::env::temp_dir().join(format!("lumora-test-presets-{}.json", std::process::id()));
        std::fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
        let restored: SavedHistoryFilters = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        std::fs::remove_file(file).unwrap();
        assert_eq!(restored.entries()[0], original.entries()[0]);
        assert_eq!(restored.entries()[1].name, "每周");
        assert_eq!(restored.entries()[1].filters, filters);
        let mut search = HistorySearch::new(captures(), Filter::All, "");
        search.apply_filters(&restored.entries()[1].filters, NOW, &midnight);
        assert_eq!(search.len(), 125);
        search.apply_filters(&restored.entries()[1].filters, NOW + 8 * DAY, &midnight);
        assert!(search.is_empty());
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
    fn saved_history_filters_restore_all_controls_and_pages_after_reload() {
        let items = captures();
        let mut search = HistorySearch::new(items.clone(), Filter::All, "");
        let filters = HistoryFilters {
            filter: Filter::Screenshots,
            time_range: HistoryTimeRange::Last7Days,
            status: HistoryStatus::WithOcr,
            tag_status: HistoryTagStatus::Tagged,
            ocr_length: HistoryOcrLength::Short,
            favorites_only: true,
            tag_filter: Some("review".into()),
            untagged_only: false,
            text_only: true,
            no_text: false,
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
    fn saved_ocr_length_round_trips_and_legacy_presets_restore_all_lengths() {
        use HistoryOcrLength::*;
        let legacy: HistoryFilters =
            serde_json::from_str(r#"{"tag_status":"tagged","status":"favorites","tag_filter":"review"}"#).unwrap();
        assert_eq!(legacy.ocr_length, All);
        assert!(!serde_json::to_string(&legacy).unwrap().contains("ocr_length"));
        let mut saved = SavedHistoryFilters::default();
        for (name, ocr_length) in [("Short", Short), ("Old", All), ("Long", Long), ("Blank", NoText)] {
            saved.save(name, HistoryFilters { ocr_length, ..legacy.clone() }).unwrap();
        }
        let restored: SavedHistoryFilters = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(restored, saved);
        let mut rows = captures()[..3].to_vec();
        rows[0].ocr_text = Some("字".repeat(101));
        rows[1].ocr_text = None;
        let mut search = HistorySearch::new(Rc::new(rows), Filter::All, "");
        search.apply_filters(&legacy, NOW, midnight);
        search.set_all_selected(true);
        for (entry, (total, checked)) in restored.entries().iter().zip([(1, 1), (3, 1), (1, 0), (1, 0)]) {
            search.apply_filters(&entry.filters, NOW, midnight);
            assert_eq!(search.filters(), &entry.filters);
            assert_eq!(search.len(), total);
            assert_eq!(search.selected().len(), checked);
            assert_eq!(search.quick_filter_counts().ocr_length.map(|(_, n)| n), [3, 1, 1, 1]);
        }
    }

    #[test]
    fn saved_tag_status_restores_checks_and_defaults_missing_fields_to_all() {
        let legacy: HistoryFilters = serde_json::from_str(r#"{"status":"with_ocr","query":"plan"}"#).unwrap();
        assert_eq!(legacy.tag_status, HistoryTagStatus::All);
        assert!(!serde_json::to_string(&legacy).unwrap().contains("tag_status"));
        let mut saved = SavedHistoryFilters::default();
        saved.save("Tagged", HistoryFilters { tag_status: HistoryTagStatus::Tagged, ..legacy.clone() }).unwrap();
        saved.save("Untagged", HistoryFilters { tag_status: HistoryTagStatus::Untagged, ..legacy.clone() }).unwrap();
        saved.save("Older", legacy.clone()).unwrap();
        let restored: SavedHistoryFilters = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(restored, saved);
        let mut search = HistorySearch::new(captures(), Filter::All, "");
        search.apply_filters(&legacy, NOW, midnight);
        search.set_all_selected(true);
        for (entry, (total, checked)) in restored.entries().iter().zip([(129, 129), (1, 0), (130, 0)]) {
            search.apply_filters(&entry.filters, NOW, midnight);
            assert_eq!(search.filters(), &entry.filters);
            assert_eq!(search.len(), total);
            assert_eq!(search.selected().len(), checked);
        }
        let old: HistoryFilters = serde_json::from_str(r#"{"untagged_only":true}"#).unwrap();
        search.apply_filters(&old, NOW, midnight);
        assert_eq!(search.filters().tag_status, HistoryTagStatus::All);
        assert_eq!(search.quick_filter_counts().tag_status.map(|(_, n)| n), [1, 0, 1]);
    }

    #[test]
    fn status_round_trips_and_legacy_presets_clear_only_the_status_restriction() {
        let legacy: HistoryFilters = serde_json::from_str(r#"{"query":"plan"}"#).unwrap();
        assert_eq!(legacy.status, HistoryStatus::All);
        assert!(!serde_json::to_string(&legacy).unwrap().contains("status"));
        let mut search = HistorySearch::new(captures(), Filter::All, "plan");
        search.set_all_selected(true);
        for (status, hits, checked) in
            [(HistoryStatus::WithoutOcr, 1, 1), (HistoryStatus::Favorites, 130, 1), (HistoryStatus::WithOcr, 130, 0)]
        {
            let filters = HistoryFilters { status, ..legacy.clone() };
            let encoded = serde_json::to_string(&filters).unwrap();
            let restored: HistoryFilters = serde_json::from_str(&encoded).unwrap();
            assert_eq!(restored, filters);
            search.apply_filters(&restored, NOW, midnight);
            assert_eq!(search.filters(), &filters);
            assert_eq!(search.len(), hits);
            assert_eq!(search.selected().len(), checked);
        }
        search.apply_filters(&legacy, NOW, midnight);
        assert_eq!(search.filters(), &legacy);
        assert_eq!(search.len(), 131);
        assert!(search.selected().is_empty());
    }

    #[test]
    fn saved_no_text_defaults_off_and_text_only_wins_conflicts_on_load_save_and_apply() {
        let mut saved: SavedHistoryFilters = serde_json::from_str(
            r#"[
                {"name":"All", "filters":{}},
                {"name":"Legacy", "filters":{"text_only":true}},
                {"name":"Both", "filters":{"text_only":true,"no_text":true}}
            ]"#,
        )
        .unwrap();
        let entries = saved.entries();
        assert_eq!(entries[0].filters, HistoryFilters::default());
        assert_eq!(entries[1].filters, HistoryFilters { text_only: true, ..Default::default() });
        assert_eq!(entries[2].filters, entries[1].filters);
        assert!(!serde_json::to_string(&saved).unwrap().contains("no_text"));
        let both = HistoryFilters { text_only: true, no_text: true, ..Default::default() };
        saved.save("Manual", both.clone()).unwrap();
        assert_eq!(saved.entries()[3].filters, saved.entries()[1].filters);

        let mut search = HistorySearch::new(captures(), Filter::All, "");
        search.set_no_text(true);
        saved.save("Unread", search.filters().clone()).unwrap();
        let restored: SavedHistoryFilters = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(saved, restored);
        search.apply_filters(&both, NOW, midnight);
        assert_eq!(search.filters(), &restored.entries()[1].filters);
        assert_eq!(search.len(), 130);
        search.apply_filters(&restored.entries()[4].filters, NOW, midnight);
        assert_eq!(search.len(), 1);
        assert!(!search.filters().text_only && search.filters().no_text);
        search.set_selected(0, true);
        search.apply_filters(&restored.entries()[0].filters, NOW, midnight);
        assert_eq!((search.len(), search.selected().len()), (131, 1));
        search.set_all_selected(true);
        search.apply_filters(&restored.entries()[4].filters, NOW, midnight);
        assert_eq!((search.len(), search.selected().len()), (1, 1));
    }

    #[test]
    fn saved_untagged_round_trip_and_conflicting_presets_are_unambiguous() {
        let mut saved: SavedHistoryFilters = serde_json::from_str(
            r#"[
            {"name":"Legacy", "filters":{"tag_filter":"review"}},
            {"name":"Both", "filters":{"tag_filter":" review ","untagged_only":true}},
            {"name":"Empty", "filters":{"tag_filter":" ","untagged_only":true}}
        ]"#,
        )
        .unwrap();
        let entries = saved.entries();
        assert!(!entries[0].filters.untagged_only);
        assert_eq!(entries[0].filters, entries[1].filters);
        assert_eq!(entries[2].filters, HistoryFilters { untagged_only: true, ..Default::default() });
        let mut search = HistorySearch::new(captures(), Filter::All, "");
        search.set_untagged_only(true);
        search.set_time_range(HistoryTimeRange::Today, NOW, midnight);
        saved.save("Inbox", search.filters().clone()).unwrap();
        let restored: SavedHistoryFilters = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(restored, saved);

        search.reset_filters();
        search.set_all_selected(true);
        search.apply_filters(&restored.entries()[3].filters, NOW, midnight);
        assert_eq!(search.len(), 1);
        assert_eq!(search.selected().len(), 1);
        assert!(search.selected().contains(&search.get(0).unwrap().path));
        search.apply_filters(&HistoryFilters::default(), NOW, midnight);
        assert_eq!((search.len(), search.selected().len()), (131, 1));
        search.apply_filters(&restored.entries()[0].filters, NOW, midnight);
        assert_eq!(search.len(), 130);
        assert!(search.selected().is_empty());
        search.apply_filters(&restored.entries()[3].filters, NOW, midnight);
        assert_eq!(search.tag_filter(), None);
        assert!(search.filters().untagged_only);
        assert_eq!(search.len(), 1);
        search.apply_filters(&restored.entries()[1].filters, NOW, midnight);
        assert!(!search.filters().untagged_only);
        assert_eq!(search.tag_filter(), Some("review"));
    }

    #[test]
    fn saved_calendar_ranges_recompute_at_rollover_and_keep_legacy_names() {
        // Monday, April 1, 2024 starts a new week and a new month in UTC+05:30.
        let boundary = 1_711_929_600 - 19_800;
        for (range, name) in [(HistoryTimeRange::ThisWeek, "this_week"), (HistoryTimeRange::ThisMonth, "this_month")] {
            let filters = HistoryFilters {
                time_range: range,
                query: "plan".into(),
                text_only: true,
                tag_filter: Some("review".into()),
                ..Default::default()
            };
            let mut saved = SavedHistoryFilters::default();
            saved.save("Calendar", filters.clone()).unwrap();
            let encoded = serde_json::to_string(&saved).unwrap();
            assert!(encoded.contains(name));
            let restored: SavedHistoryFilters = serde_json::from_str(&encoded).unwrap();
            let preset = &restored.entries()[0].filters;
            assert_eq!(preset, &filters);

            let mut rows = Vec::new();
            for (i, created) in [boundary, boundary - 1].into_iter().enumerate() {
                let mut row = HistoryItem::new(
                    format!("test-{i}.png").into(),
                    ItemKind::Screenshot,
                    FileMeta { created, ..Default::default() },
                );
                row.tags.insert("review".into());
                row.ocr_text = Some("Project PLAN".into());
                rows.push(row);
            }
            let mut search = HistorySearch::new(Rc::new(rows), Filter::All, "");
            search.apply_filters(preset, boundary - 1, midnight);
            assert_eq!(search.len(), 1);
            assert_eq!(search.get(0).unwrap().created_at, boundary - 1);
            search.set_all_selected(true);
            search.apply_filters(preset, boundary, midnight);
            assert_eq!(search.len(), 1);
            assert_eq!(search.get(0).unwrap().created_at, boundary);
            assert!(search.selected().is_empty());
        }
        for (name, range) in
            [("last7_days", HistoryTimeRange::Last7Days), ("last30_days", HistoryTimeRange::Last30Days)]
        {
            assert_eq!(serde_json::from_value::<HistoryTimeRange>(serde_json::json!(name)).unwrap(), range);
        }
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
    fn type_favorites_named_tag_and_text_changes_clear_selection_even_for_unchanged_hits() {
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
