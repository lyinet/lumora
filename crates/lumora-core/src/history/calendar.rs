//! Local calendar navigation. A saved day is a civil date. Resolve its
//! boundaries against the same local calendar as the relative ranges.
use std::fmt;

use serde::{Deserialize, Serialize};

use super::{HistoryDay, DAY};
use crate::format::civil_from_days;

#[cfg(test)]
mod tests;

/// Days relative to Thursday, 1970-01-01. The epoch can be Wednesday locally.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HistoryDate(i32);

impl fmt::Display for HistoryDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (y, m, d) = civil_from_days(self.0.into());
        write!(f, "{y:04}-{m:02}-{d:02}")
    }
}

impl From<HistoryDate> for String {
    fn from(value: HistoryDate) -> Self {
        value.to_string()
    }
}

impl TryFrom<String> for HistoryDate {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value).ok_or("invalid history date")
    }
}

impl HistoryDate {
    // Include the entire first local month for a correctly aligned December grid.
    const MIN: i32 = -31;
    const MAX: i32 = 2_932_896; // 9999-12-31

    pub fn parse(date: &str) -> Option<Self> {
        if date.len() != 10
            || !date.bytes().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == b'-' } else { c.is_ascii_digit() })
        {
            return None;
        }
        let year: i32 = date[..4].parse().ok()?;
        let month: usize = date[5..7].parse().ok()?;
        let day: i32 = date[8..].parse().ok()?;
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let lengths = [31, 28 + i32::from(leap), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        if !(1..=12).contains(&month) || !(1..=lengths[month - 1]).contains(&day) {
            return None;
        }
        let before = |y: i32| 365 * y + y / 4 - y / 100 + y / 400;
        let ordinal = before(year - 1) - before(1969) + lengths[..month - 1].iter().sum::<i32>() + day - 1;
        (Self::MIN..=Self::MAX).contains(&ordinal).then_some(Self(ordinal))
    }

    pub(super) fn utc_midnight(self) -> Option<u64> {
        Some(u64::try_from(self.0).ok()? * DAY)
    }

    pub fn local(instant: u64, day: HistoryDay) -> Option<Self> {
        let date = Self::at(instant, day)?;
        (Self::MIN..=Self::MAX).contains(&date.0).then_some(date)
    }

    fn at(instant: u64, day: HistoryDay) -> Option<Self> {
        if day.start > instant || !(1..=7).contains(&day.weekday) {
            return None;
        }
        // A local date differs from the UTC date by at most one day. The
        // weekday disambiguates UTC+14 and UTC-10 even at identical midnights.
        let utc = i32::try_from(instant / DAY).ok()?;
        let weekday = (utc % 7 + 4) % 7 + 1;
        let delta = (i32::from(day.weekday) - weekday + 3).rem_euclid(7) - 3;
        if delta.abs() > 1 {
            return None;
        }
        utc.checked_add(delta).map(Self)
    }

    fn first(self) -> Self {
        Self(self.0 + 1 - civil_from_days(self.0.into()).2 as i32)
    }

    pub fn month_label(self) -> String {
        let (y, m, _) = civil_from_days(self.0.into());
        format!("{y:04}-{m:02}")
    }

    /// First representable second on or after this date. At the following
    /// UTC midnight all local clocks have reached the requested date. Walk
    /// back by actual day starts, including across a skipped civil date.
    fn start(self, local_day: &impl Fn(u64) -> HistoryDay) -> Option<u64> {
        let mut probe = (self.0 + 1).max(0) as u64 * DAY;
        let mut next = None;
        loop {
            let day = local_day(probe);
            let here = Self::at(probe, day)?;
            if here.0 < self.0 {
                return next;
            }
            if here == self || day.start == 0 {
                return Some(day.start);
            }
            if next.is_some() {
                // The preceding day must have a different civil date.
                return None;
            }
            next = Some(day.start);
            probe = day.start - 1;
        }
    }

    pub(super) fn bounds(self, local_day: &impl Fn(u64) -> HistoryDay) -> Option<(u64, u64)> {
        let start = self.start(local_day)?;
        let end = Self(self.0 + 1).start(local_day)?;
        (start < end).then(|| (start, end - 1))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarDay {
    pub date: HistoryDate,
    pub count: usize,
    start: u64,
    end: u64,
}

impl CalendarDay {
    pub fn available(&self) -> bool {
        self.start < self.end
    }

    /// Logarithmic levels keep sparse days visible alongside busy days.
    pub fn heat(&self) -> u32 {
        self.count.checked_ilog2().map_or(0, |log| (log + 1).min(5))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryMonth {
    first: HistoryDate,
    end: HistoryDate,
    days: Vec<CalendarDay>,
}

impl HistoryMonth {
    pub(super) fn new(date: HistoryDate, local_day: &impl Fn(u64) -> HistoryDay) -> Option<Self> {
        let first = date.first();
        let end = HistoryDate(first.0 + 31).first();
        let mut start = first.start(local_day)?;
        let mut days = Vec::with_capacity((end.0 - first.0) as usize);
        for ordinal in first.0..end.0 {
            let until = HistoryDate(ordinal + 1).start(local_day)?;
            if until < start {
                return None;
            }
            days.push(CalendarDay { date: HistoryDate(ordinal), count: 0, start, end: until });
            start = until;
        }
        Some(Self { first, end, days })
    }

    pub fn days(&self) -> &[CalendarDay] {
        &self.days
    }

    /// Empty cells before the first date, in a Monday-first grid.
    pub fn leading(&self) -> usize {
        (self.first.0 + 3).rem_euclid(7) as usize
    }

    pub fn previous(&self) -> Option<HistoryDate> {
        (self.first.0 > HistoryDate::MIN).then(|| HistoryDate(self.first.0 - 1).first())
    }

    pub fn next(&self) -> Option<HistoryDate> {
        (self.end.0 <= HistoryDate::MAX).then_some(self.end)
    }

    pub(super) fn at_mut(&mut self, instant: u64) -> Option<&mut CalendarDay> {
        if instant < self.days.first()?.start || instant >= self.days.last()?.end {
            return None;
        }
        let i = self.days.partition_point(|d| d.end <= instant);
        self.days.get_mut(i)
    }
}
