//! Read-only counts over one complete index snapshot, including the archive.
use super::{browse::indexed_text, HistoryItem, ItemKind};
use crate::i18n::Msg;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default, Debug, PartialEq, Eq)]
pub struct LibraryStatistics {
    pub total: usize,
    pub screenshots: usize,
    pub with_ocr: usize,
    pub favorites: usize,
    pub archived: usize,
    /// Local calendar months in descending order, omitting empty months.
    pub months: Vec<(String, usize)>,
    /// Most frequent first, then exact tag name for ties.
    pub top_tags: Vec<(String, usize)>,
}

impl LibraryStatistics {
    pub const TAG_LIMIT: usize = 10;

    /// The date callback uses the same local YYYY-MM-DD as the OCR list.
    /// Reject ambiguous paths instead of counting contradictory records twice.
    pub fn collect(items: &[HistoryItem], local_date: impl Fn(u64) -> String) -> Result<Self, Msg> {
        let mut stats = Self { total: items.len(), ..Self::default() };
        let mut seen = HashSet::new();
        let mut tags = HashMap::new();
        let mut months = BTreeMap::new();
        for item in items {
            if !seen.insert(&item.path) {
                return Err(Msg::HistoryStatsConflict);
            }
            stats.favorites += usize::from(item.favorite);
            stats.archived += usize::from(item.archived);
            for tag in &item.tags {
                *tags.entry(tag.as_str()).or_insert(0usize) += 1;
            }
            if item.kind == ItemKind::Screenshot {
                stats.screenshots += 1;
                stats.with_ocr += usize::from(indexed_text(item).is_some());
                let date = local_date(item.created_at);
                let (month, _) = date.rsplit_once('-').ok_or(Msg::HistoryStatsDateError)?;
                *months.entry(month.to_owned()).or_insert(0) += 1;
            }
        }
        stats.months = months.into_iter().rev().collect();
        let mut ranks: Vec<_> = tags.into_iter().collect();
        ranks.sort_unstable_by(|(a, n), (b, m)| m.cmp(n).then_with(|| a.cmp(b)));
        stats.top_tags = ranks.into_iter().take(Self::TAG_LIMIT).map(|(name, n)| (name.into(), n)).collect();
        Ok(stats)
    }

    pub fn ocr_percent(&self) -> Option<f64> {
        (self.screenshots > 0).then(|| self.with_ocr as f64 * 100.0 / self.screenshots as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::FileMeta;

    fn shot(id: u64) -> HistoryItem {
        HistoryItem::new(
            format!("virtual/{id}.png").into(),
            ItemKind::Screenshot,
            FileMeta { created: id, ..Default::default() },
        )
    }

    #[test]
    fn whole_library_is_read_only_and_months_and_ocr_only_count_screenshots() {
        let mut rows: Vec<_> = (1..=5).map(shot).collect();
        rows[0].ocr_text = Some("字".into());
        rows[1].ocr_text = Some(" \n　".into());
        rows[1].favorite = true;
        rows[2].archived = true;
        rows[3].kind = ItemKind::Recording;
        rows[3].favorite = true;
        rows[4].kind = ItemKind::Document;
        rows[4].ocr_text = Some("Ignored".into());
        rows[4].archived = true;
        rows[4].tags.insert("同名".into());
        rows[0].tags.insert("同名".into());
        rows[0].tags.insert("Tag".into());
        rows[0].tags.insert("tag".into());
        let before = rows.clone();
        let stats = LibraryStatistics::collect(&rows, |t| match t {
            1 => "2025-12-31".into(),
            2 | 3 => "2026-01-01".into(),
            _ => panic!("unexpected non-image date"),
        })
        .unwrap();
        assert_eq!(rows, before);
        assert_eq!((stats.total, stats.screenshots, stats.favorites, stats.archived), (5, 3, 2, 2));
        assert_eq!(stats.months, [("2026-01".into(), 2), ("2025-12".into(), 1)]);
        assert_eq!(stats.top_tags, [("同名".into(), 2), ("Tag".into(), 1), ("tag".into(), 1)]);
        assert_eq!(format!("{:.1}", stats.ocr_percent().unwrap()), "33.3");
    }

    #[test]
    fn empty_no_screenshots_collisions_and_top_cutoff() {
        let empty = LibraryStatistics::collect(&[], |_| unreachable!()).unwrap();
        assert_eq!(empty, LibraryStatistics::default());
        assert_eq!(empty.ocr_percent(), None);
        let mut item = shot(1);
        item.kind = ItemKind::Recording;
        item.tags.extend((0..14).map(|n| format!("T{n:02}")));
        let stats = LibraryStatistics::collect(std::slice::from_ref(&item), |_| unreachable!()).unwrap();
        assert_eq!(stats.ocr_percent(), None);
        assert_eq!(stats.top_tags.len(), 10);
        assert_eq!(stats.top_tags[9].0, "T09");
        assert_eq!(
            LibraryStatistics::collect(&[item.clone(), item], |_| unreachable!()),
            Err(Msg::HistoryStatsConflict)
        );
        assert_eq!(LibraryStatistics::collect(&[shot(2)], |_| String::new()), Err(Msg::HistoryStatsDateError));
    }
}
