// The harness compiles the real history menu and page controller. Only the
// AppKit modal loop is replaced, including a chance to publish during it.
mod dialog {
    use super::*;
    use std::collections::VecDeque;

    pub struct Shown {
        pub month: HistoryMonth,
        pub summary: String,
        pub labels: Vec<String>,
        pub changed: bool,
    }

    thread_local! {
        pub static CHOICES: RefCell<VecDeque<Choice>> = RefCell::new(VecDeque::new());
        pub static SEEN: RefCell<Vec<Shown>> = RefCell::new(Vec::new());
        pub static DURING: RefCell<Option<Vec<HistoryItem>>> = RefCell::new(None);
        pub static ERROR: Cell<Option<Msg>> = Cell::new(None);
    }

    pub fn message(_: (), key: Msg) {
        ERROR.set(Some(key));
    }

    pub fn show(state: &Rc<State>, page: &Page, changed: bool) -> Option<Choice> {
        SEEN.with(|seen| {
            seen.borrow_mut().push(Shown {
                month: page.month.clone(),
                summary: page.summary(),
                labels: (0..page.month.days().len()).map(|i| page.day_label(i)).collect(),
                changed,
            })
        });
        if let Some(items) = DURING.take() {
            HistoryWindow { state: state.clone() }.set_snapshot(Rc::new(items), 0, 0);
        }
        CHOICES.with(|q| q.borrow_mut().pop_front())
    }
}

const DAY: u64 = 86_400;

fn open(s: &Rc<State>, choices: &[Choice]) -> Vec<dialog::Shown> {
    dialog::CHOICES.replace(choices.iter().copied().collect());
    let index = s.time_range.items.borrow().iter().position(|title| title == tr(Msg::HistoryCalendar)).unwrap();
    s.time_range.selectItemAtIndex(index as isize);
    s.time_menu_action();
    assert!(dialog::CHOICES.take().is_empty());
    dialog::SEEN.take()
}

fn selected_title(s: &State) -> String {
    s.time_range.items.borrow()[s.time_range.selected.get() as usize].clone()
}

#[test]
fn menu_pages_leap_day_cross_year_and_language_keep_selection_and_presets() {
    NOW.set(APRIL + 20);
    let march = APRIL - 31 * DAY;
    let feb29 = march - DAY;
    let times = [APRIL, march, march - 1, feb29, feb29 - 1];
    for (lang, command) in [(Language::En, "Calendar…"), (Language::ZhHans, "日历…"), (Language::ZhHant, "日曆…")]
    {
        set_language(lang);
        let s = window(HistoryTimeRange::All, &times);
        let w = HistoryWindow { state: s.clone() };
        assert_eq!(s.time_range.items.borrow()[6], command);
        assert_eq!(tr(Msg::HistoryCalendarWeekdays).split_whitespace().count(), 7);
        let seen = open(&s, &[Choice::Previous, Choice::Previous, Choice::Day(28)]);
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[0].month.days()[0].count, 1);
        assert_eq!(seen[1].month.days()[0].count, 1);
        assert_eq!(seen[2].month.leading(), 3);
        assert_eq!(seen[2].month.days().len(), 29);
        assert_eq!(seen[2].month.days()[28].heat(), 2);
        assert_eq!(seen[2].labels[28], trf(Msg::HistoryCalendarCount, &[&"2024-02-29", &2]));
        assert_eq!(seen[2].summary, trf(Msg::HistoryCalendarCount, &[&"2024-02", &3]));
        assert_eq!(selected_title(&s), "2024-02-29");
        assert_eq!(s.search.borrow().selected().len(), 2);
        assert_eq!(s.search.borrow().iter().map(|r| r.created_at).collect::<Vec<_>>(), [march - 1, feb29]);
        let seen = open(&s, &[Choice::Previous, Choice::Previous, Choice::Next, Choice::Current]);
        let label = trf(Msg::HistoryCalendarCount, &[&"2024-02-29", &2]);
        assert_eq!(seen[0].labels[28], trf(Msg::HistoryCalendarSelected, &[&label]));
        assert_eq!(seen[2].month.days()[0].date.month_label(), "2023-12");
        assert_eq!(seen[3].month.days()[0].date.month_label(), "2024-01");
        assert_eq!(seen[4].month.days()[0].date.month_label(), "2024-04");
        assert_eq!(selected_title(&s), "2024-02-29");
        let mut presets = history::SavedHistoryFilters::default();
        presets.save("Day", s.search.borrow().filters().clone()).unwrap();
        s.saved_filters.saved.replace(presets);
        s.show_all_captures();
        assert_eq!(s.time_range.items.borrow().len(), 7);
        s.saved_filter_action(FIRST_FILTER);
        w.relabel();
        assert_eq!(selected_title(&s), "2024-02-29");
        assert_eq!(s.search.borrow().len(), 2);
        s.time_range.selectItemAtIndex(1);
        s.time_menu_action();
        assert_eq!(selected_title(&s), tr(Msg::HistoryTimeRangeToday));
        assert_eq!(s.search.borrow().len(), 1);
        assert!(s.search.borrow().selected().is_empty());
    }
}

#[test]
fn all_pages_preserve_search_and_recover_from_empty_date_and_empty_month() {
    NOW.set(APRIL + 3600);
    let mut times = (0..PAGE as u64 + 9).map(|i| APRIL + i).collect::<Vec<_>>();
    times.push(APRIL - 1);
    let s = window(HistoryTimeRange::Today, &times);
    s.update_query(".png");
    let seen = open(&s, &[Choice::Previous, Choice::Previous, Choice::Next, Choice::Day(30)]);
    assert_eq!(seen[0].month.days()[0].count, PAGE + 9);
    assert_eq!(seen[1].month.days()[30].count, 1);
    assert_eq!(seen[2].summary, tr(Msg::HistoryCalendarEmptyMonth));
    assert_eq!(s.search.borrow().len(), 1);
    assert_eq!(s.search.borrow().filters().query, ".png");
    open(&s, &[Choice::Day(0)]);
    assert_eq!(selected_title(&s), "2024-03-01");
    assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryCalendarEmptyDay));
    assert_eq!(s.empty_detail.stringValue(), tr(Msg::HistoryCalendarEmptyHelp));
    assert!(!s.empty_reset.hidden.get());
    s.time_range.selectItemAtIndex(0);
    s.time_menu_action();
    assert_eq!(s.search.borrow().len(), PAGE + 10);
    assert_eq!(s.search.borrow().filters().query, ".png");
    assert_eq!(s.limit.get(), PAGE);
    assert!(s.search.borrow().selected().is_empty());
    assert_eq!(open(&window(HistoryTimeRange::All, &[]), &[])[0].summary, tr(Msg::HistoryCalendarEmptyMonth));
}

#[test]
fn new_snapshot_while_open_requires_another_click_even_when_month_total_matches() {
    NOW.set(APRIL + DAY + 1);
    let s = window(HistoryTimeRange::Today, &[APRIL]);
    dialog::DURING.replace(Some(rows(&[APRIL + DAY])));
    let seen = open(&s, &[Choice::Day(0)]);
    assert_eq!(seen.len(), 2);
    assert!(!seen[0].changed && seen[1].changed);
    assert_eq!(seen[1].month.days()[0].count, 0);
    assert_eq!(seen[1].month.days()[1].count, 1);
    assert_eq!(s.search.borrow().time_range(), HistoryTimeRange::Today);
    assert_eq!(selected_title(&s), tr(Msg::HistoryTimeRangeToday));
    dialog::DURING.replace(Some(rows(&[APRIL, APRIL + DAY])));
    let seen = open(&s, &[Choice::Day(1), Choice::Day(0)]);
    assert!(seen[1].changed);
    assert_eq!(selected_title(&s), "2024-04-01");
    assert_eq!(s.search.borrow().get(0).unwrap().created_at, APRIL);
}

#[test]
fn cancel_loading_clock_failure_and_invalid_callback_leave_filter_and_checks_untouched() {
    NOW.set(APRIL + 1);
    let s = window(HistoryTimeRange::ThisMonth, &[APRIL, APRIL - 1]);
    let checked = s.search.borrow().selected().clone();
    open(&s, &[Choice::Previous]);
    assert_eq!(dialog::ERROR.take(), None);
    s.loading.set(true);
    assert!(open(&s, &[]).is_empty());
    assert_eq!(dialog::ERROR.take(), Some(Msg::HistoryLoading));
    s.loading.set(false);
    open(&s, &[Choice::Day(30)]); // April has no 31st.
    assert_eq!(dialog::ERROR.take(), Some(Msg::HistoryCalendarUnavailable));
    NOW.set(u64::MAX);
    assert!(open(&s, &[]).is_empty());
    assert_eq!(dialog::ERROR.take(), Some(Msg::HistoryCalendarUnavailable));
    assert_eq!(selected_title(&s), tr(Msg::HistoryTimeRangeThisMonth));
    assert_eq!(s.search.borrow().selected(), &checked);
}

#[test]
fn fixed_date_survives_midnight_and_new_snapshot_fills_only_that_empty_day() {
    NOW.set(APRIL + 1);
    let s = window(HistoryTimeRange::Today, &[APRIL]);
    let w = HistoryWindow { state: s.clone() };
    open(&s, &[Choice::Previous, Choice::Day(30)]);
    assert!(s.search.borrow().is_empty());
    NOW.set(APRIL + 30 * DAY);
    s.refresh_overview();
    w.set_snapshot(Rc::new(rows(&[APRIL + 30 * DAY, APRIL, APRIL - 1, APRIL - DAY, APRIL - DAY - 1])), 0, 0);
    assert_eq!(selected_title(&s), "2024-03-31");
    assert_eq!(s.search.borrow().iter().map(|r| r.created_at).collect::<Vec<_>>(), [APRIL - 1, APRIL - DAY]);
    assert!(s.empty_title.hidden.get());
    assert_eq!(open(&s, &[])[0].month.days()[30].count, 2);
    assert!(s.search.borrow().selected().is_empty());
}
