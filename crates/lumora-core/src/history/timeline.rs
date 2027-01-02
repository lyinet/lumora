//! A chronological view of the original snapshot, independent of grid order,
//! the current filter, and pagination. No image reads or new OCR requests.
use super::{HistoryItem, ItemKind};
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

mod diff;
pub use diff::{compare, Change, Comparison, Line};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Window,
    Application,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    SelectScreenshot,
    NoSource,
    Ambiguous,
}

pub struct Timeline {
    items: Rc<Vec<HistoryItem>>,
    anchor: usize,
    window: Vec<usize>,
    application: Vec<usize>,
    scope: Scope,
    first: usize,
}

/// Only the captured window can identify a series. A filename, a manual
/// title or the frontmost app could join unrelated screenshots.
fn source(item: &HistoryItem) -> Option<(&str, &str)> {
    let source = item.current_source(item.file_identity)?;
    let app = source.app.trim();
    let title = source.window_title.trim();
    (!app.is_empty() || !title.is_empty()).then_some((app, title))
}

impl Timeline {
    pub fn new(items: Rc<Vec<HistoryItem>>, selected: &Path) -> Result<Self, Error> {
        let anchor = items.iter().position(|row| row.path == selected).ok_or(Error::SelectScreenshot)?;
        let item = &items[anchor];
        if item.kind != ItemKind::Screenshot {
            return Err(Error::SelectScreenshot);
        }
        let (app, title) = source(item).ok_or(Error::NoSource)?;
        // A path is also the reopen key. Never choose an arbitrary row when
        // several captures, even in different sections, have the same key.
        let mut seen = HashSet::new();
        let mut repeated = HashSet::new();
        for row in items.iter() {
            if !seen.insert(&row.path) {
                repeated.insert(&row.path);
            }
        }
        if repeated.contains(&item.path) {
            return Err(Error::Ambiguous);
        }
        let mut window = Vec::new();
        let mut application = Vec::new();
        for (i, row) in items.iter().enumerate() {
            if row.archived != item.archived || row.kind != ItemKind::Screenshot || repeated.contains(&row.path) {
                continue;
            }
            let Some((other_app, other_title)) = source(row) else { continue };
            if app != other_app {
                continue;
            }
            if !title.is_empty() && title == other_title {
                window.push(i);
            }
            if !app.is_empty() {
                application.push(i);
            }
        }
        for group in [&mut window, &mut application] {
            group.sort_unstable_by_key(|&i| (items[i].created_at, &items[i].path));
        }
        let scope = if window.is_empty() { Scope::Application } else { Scope::Window };
        let mut timeline = Self { items, anchor, window, application, scope, first: 0 };
        timeline.set_scope(scope);
        Ok(timeline)
    }

    pub fn anchor(&self) -> &HistoryItem {
        &self.items[self.anchor]
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    fn indices(&self, scope: Scope) -> &[usize] {
        match scope {
            Scope::Window => &self.window,
            Scope::Application => &self.application,
        }
    }

    pub fn supports(&self, scope: Scope) -> bool {
        !self.indices(scope).is_empty()
    }

    /// Re-center both scopes on the screenshot checked in History.
    pub fn set_scope(&mut self, scope: Scope) {
        if let Some(at) = self.indices(scope).iter().position(|&i| i == self.anchor) {
            self.scope = scope;
            self.first = at.saturating_sub(1);
        }
    }

    pub fn moments(&self) -> impl ExactSizeIterator<Item = &HistoryItem> {
        self.indices(self.scope).iter().map(|&i| &self.items[i])
    }

    pub fn pair_count(&self) -> usize {
        self.moments().len() - 1
    }

    pub fn position(&self) -> usize {
        self.first
    }

    pub fn select_pair(&mut self, position: usize) {
        if position < self.pair_count() {
            self.first = position;
        }
    }

    pub fn pair(&self) -> (&HistoryItem, Option<&HistoryItem>) {
        let group = self.indices(self.scope);
        (&self.items[group[self.first]], group.get(self.first + 1).map(|&i| &self.items[i]))
    }

    pub fn comparison(&self) -> Comparison<'_> {
        let (first, second) = self.pair();
        match second {
            None => Comparison::Single,
            Some(second) => compare(first.ocr_text.as_deref(), second.ocr_text.as_deref()),
        }
    }
}

#[cfg(test)]
mod tests;
