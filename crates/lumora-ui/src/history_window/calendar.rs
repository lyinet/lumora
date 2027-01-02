//! Capture time menu and modal calendar. Never hold a search borrow while
//! AppKit pumps events (new snapshots and OCR patches can arrive meanwhile).
mod dialog;

use super::*;
use lumora_core::history::{albums::AlbumDraft, HistoryDate, HistoryMonth};

#[derive(Clone, Copy)]
enum Choice {
    Previous,
    Next,
    Current,
    Day(usize),
}

#[derive(PartialEq, Eq)]
struct Page {
    month: HistoryMonth,
    filters: HistoryFilters,
    album: Option<AlbumDraft>,
    archive: bool,
}

impl Page {
    fn read(search: &HistorySearch, date: HistoryDate, local_day: impl Fn(u64) -> HistoryDay) -> Option<Self> {
        Some(Self {
            month: search.calendar(date, local_day)?,
            filters: search.filters().clone(),
            album: search.active_album().and_then(|i| search.albums().entries().nth(i).cloned()),
            archive: search.in_archive(),
        })
    }

    fn summary(&self) -> String {
        let total: usize = self.month.days().iter().map(|d| d.count).sum();
        if total == 0 {
            tr(Msg::HistoryCalendarEmptyMonth).to_owned()
        } else {
            trf(Msg::HistoryCalendarCount, &[&self.month.days()[0].date.month_label(), &total])
        }
    }

    fn day_label(&self, i: usize) -> String {
        let day = &self.month.days()[i];
        if !day.available() {
            return trf(Msg::HistoryCalendarSkipped, &[&day.date]);
        }
        let label = trf(Msg::HistoryCalendarCount, &[&day.date, &day.count]);
        if self.filters.time_range == HistoryTimeRange::Day(day.date) {
            trf(Msg::HistoryCalendarSelected, &[&label])
        } else {
            label
        }
    }
}

impl State {
    pub(super) fn time_menu_action(self: &Rc<Self>) {
        let index = self.time_range.indexOfSelectedItem() as usize;
        if let Some(&range) = HistoryTimeRange::ALL.get(index) {
            self.update_time_range(range);
            return;
        }
        // The command is not itself a range. Restore the popup even on Cancel.
        Self::configure_time_range(&self.time_range, self.search.borrow().time_range());
        if index == HistoryTimeRange::ALL.len() {
            if self.loading.get() {
                dialog::message(self.mtm, Msg::HistoryLoading);
            } else if self.pick_date().is_none() {
                dialog::message(self.mtm, Msg::HistoryCalendarUnavailable);
            }
        }
    }

    fn pick_date(self: &Rc<Self>) -> Option<()> {
        let mut date = match self.search.borrow().time_range() {
            HistoryTimeRange::Day(day) => Some(day),
            _ => None,
        };
        let mut changed = false;
        loop {
            let (now, local_day) = local_clock();
            let anchor = match date {
                Some(day) => day,
                None => HistoryDate::local(now, local_day(now))?,
            };
            let page = Page::read(&self.search.borrow(), anchor, local_day)?;
            let Some(choice) = dialog::show(self, &page, changed) else { return Some(()) };
            changed = false;
            date = match choice {
                Choice::Previous => Some(page.month.previous()?),
                Choice::Next => Some(page.month.next()?),
                Choice::Current => None,
                Choice::Day(i) => {
                    let cell = page.month.days().get(i).filter(|day| day.available())?;
                    let (now, local_day) = local_clock();
                    // Compare the displayed scope, counts and exact day boundaries
                    // again, then apply with this same clock and fresh snapshot.
                    if Page::read(&self.search.borrow(), anchor, &local_day)? != page {
                        changed = true;
                        date = Some(anchor);
                        continue;
                    }
                    self.apply_time_range(HistoryTimeRange::Day(cell.date), now, local_day);
                    return Some(());
                }
            };
        }
    }
}
