use super::*;
use crate::history::albums::{AlbumDraft, SmartAlbums};
use crate::history::{
    FileMeta, Filter, HistoryFilters, HistoryItem, HistorySearch, HistorySort, HistoryTimeRange, ItemKind,
};
use std::rc::Rc;

fn date(s: &str) -> HistoryDate {
    HistoryDate::parse(s).unwrap()
}

fn utc(t: u64) -> HistoryDay {
    HistoryDay::fixed_offset(t, 0)
}

fn item(created: u64) -> HistoryItem {
    HistoryItem::new(
        format!("virtual/{created}.png").into(),
        ItemKind::Screenshot,
        FileMeta { created, ..Default::default() },
    )
}

const FEB29: u64 = 1_709_164_800;

#[test]
fn civil_dates_validate_before_preset_restore_and_keep_relative_names() {
    for s in ["", "2024-2-01", "2024-00-00", "2024-13-01", "2100-02-29", "2023-02-29", "2024-04-31", "1969-11-30"] {
        assert!(HistoryDate::parse(s).is_none());
        assert!(serde_json::from_value::<HistoryTimeRange>(serde_json::json!({"day": s})).is_err());
    }
    for s in ["1969-12-31", "1970-01-01", "2000-02-29", "2024-02-29", "9999-12-31"] {
        let range = HistoryTimeRange::Day(date(s));
        let json = serde_json::to_value(range).unwrap();
        assert_eq!(json, serde_json::json!({"day": s}));
        assert_eq!(serde_json::from_value::<HistoryTimeRange>(json).unwrap(), range);
    }
    assert_eq!(serde_json::to_string(&HistoryTimeRange::ThisWeek).unwrap(), "\"this_week\"");
    assert_eq!(date("2024-02-29").utc_midnight(), Some(FEB29));
    assert_eq!(date("9999-12-31").0, HistoryDate::MAX);
}

#[test]
fn month_layout_handles_six_weeks_leap_centuries_and_limits() {
    for (iso, days, leading, previous, next) in [
        ("1969-12-31", 31, 0, None, Some("1970-01-01")),
        ("2000-02-01", 29, 1, Some("2000-01-01"), Some("2000-03-01")),
        ("2023-12-31", 31, 4, Some("2023-11-01"), Some("2024-01-01")),
        ("2024-01-31", 31, 0, Some("2023-12-01"), Some("2024-02-01")),
        ("2024-12-31", 31, 6, Some("2024-11-01"), Some("2025-01-01")),
        ("2100-02-28", 28, 0, Some("2100-01-01"), Some("2100-03-01")),
        ("9999-12-31", 31, 2, Some("9999-11-01"), None),
    ] {
        let page = HistoryMonth::new(date(iso), &utc).unwrap();
        assert_eq!(page.days().len(), days);
        assert_eq!(page.leading(), leading);
        assert_eq!(page.previous(), previous.map(date));
        assert_eq!(page.next(), next.map(date));
        assert!(page.days().iter().all(|d| d.count == 0 && d.heat() == 0));
    }
}

#[test]
fn full_local_day_and_heat_agree_across_pages_with_album_filters_and_archive() {
    let midnight = FEB29 - 19_800;
    let local = |t| HistoryDay::fixed_offset(t, 19_800);
    let mut rows = (0..245).map(|i| item(midnight + i)).collect::<Vec<_>>();
    rows.extend([item(midnight - 1), item(midnight + DAY - 1), item(midnight + DAY)]);
    for row in &mut rows {
        row.tags.insert("Group".into());
        row.ocr_text = Some("ticket sample".into());
        row.favorite = true;
    }
    rows[0].tags.clear();
    rows[1].favorite = false;
    rows[2].ocr_text = Some("sample".into());
    rows[3].ocr_text = Some("ticket".into());
    rows[4].archived = true;
    let mut book = SmartAlbums::default();
    book.put(None, AlbumDraft { name: "Test".into(), keywords: "ticket".into(), ..Default::default() }).unwrap();
    let mut search = HistorySearch::new(Rc::new(rows), Filter::All, "");
    search.set_albums(book, Some(0));
    search.set_tag_filter(Some("Group"));
    search.set_favorites_only(true);
    search.set_query("sample");
    search.set_sort(HistorySort::OldestFirst);
    search.set_all_selected(true);
    let day = date("2024-02-29");
    let page = search.calendar(day, local).unwrap();
    assert_eq!(page.days()[28].count, 241);
    assert_eq!(page.days()[28].heat(), 5);
    assert_eq!(page.days()[27].count, 1);
    assert_eq!(page.days()[27].heat(), 1);
    assert_eq!(search.selected().len(), 243);
    search.set_time_range(HistoryTimeRange::Day(day), midnight + 20, local);
    assert_eq!(search.len(), 241);
    assert_eq!(search.selected().len(), 241);
    assert_eq!(search.iter().last().unwrap().created_at, midnight + DAY - 1);
    assert_eq!(search.calendar(day, local).unwrap(), page);
    assert_eq!(search.calendar(page.next().unwrap(), local).unwrap().days()[0].count, 1);
    search.set_archive(true);
    assert_eq!(search.calendar(day, local).unwrap().days()[28].count, 1);
    assert_eq!(search.time_range(), HistoryTimeRange::All);
}

#[test]
fn local_boundaries_follow_short_and_long_days_without_leaking_adjacent_seconds() {
    for shift in [3600i32, -3600] {
        let local = |t| {
            if t < FEB29 + 7200 {
                utc(t)
            } else {
                let mut day = HistoryDay::fixed_offset(t, shift);
                if day.day_of_month == 29 && t < FEB29 + 2 * DAY {
                    day.start = FEB29;
                }
                day
            }
        };
        let next = (FEB29 + DAY).saturating_add_signed(-i64::from(shift));
        let day = date("2024-02-29");
        assert_eq!(day.bounds(&local), Some((FEB29, next - 1)));
        let mut month = HistoryMonth::new(day, &local).unwrap();
        assert_eq!(month.at_mut(FEB29 - 1).unwrap().date, date("2024-02-28"));
        assert_eq!(month.at_mut(next - 1).unwrap().date, day);
        assert!(month.at_mut(next).is_none());
    }
}

#[test]
fn skipped_day_is_disabled_and_restored_filter_never_broadens_to_all_time() {
    // UTC-10 to UTC+14 skips February 29 at the shared midnight.
    let boundary = FEB29 + 10 * 3600;
    let local = |t| HistoryDay::fixed_offset(t, if t < boundary { -36_000 } else { 50_400 });
    let day = date("2024-02-29");
    let mut search = HistorySearch::new(Rc::new(vec![item(boundary), item(boundary - 1)]), Filter::All, "");
    let feb = search.calendar(day, local).unwrap();
    assert!(!feb.days()[28].available());
    assert_eq!(feb.days()[27].count, 1);
    assert_eq!(search.calendar(feb.next().unwrap(), local).unwrap().days()[0].count, 1);
    let saved = HistoryFilters { time_range: HistoryTimeRange::Day(day), ..HistoryFilters::default() };
    search.apply_filters(&saved, boundary, local);
    assert!(search.is_empty());
    search.refresh_overview(boundary, utc);
    assert_eq!(search.len(), 2);
    search.refresh_overview(boundary + DAY, local);
    assert!(search.is_empty());
}

#[test]
fn invalid_clock_is_rejected_and_western_epoch_stays_in_december() {
    let bad = |t| HistoryDay { start: t + 1, weekday: 0, day_of_month: 0 };
    assert!(HistoryMonth::new(date("2024-01-01"), &bad).is_none());
    assert_eq!(HistoryDate::local(u64::MAX, utc(0)), None);
    let west = |t| {
        if t < 3600 {
            HistoryDay { start: 0, weekday: 4, day_of_month: 31 }
        } else {
            HistoryDay::fixed_offset(t, -3600)
        }
    };
    let d = HistoryDate::local(0, west(0)).unwrap();
    assert_eq!(d, date("1969-12-31"));
    assert_eq!(d.bounds(&west), Some((0, 3599)));
    let month = HistoryMonth::new(d, &west).unwrap();
    assert_eq!(month.days().iter().filter(|d| d.available()).count(), 1);
}
