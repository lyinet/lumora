//! Saved-filter commands share the tag row, including when there are no hits.

use super::*;
use lumora_core::history::{FilterNameError, SavedHistoryFilters};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn};

pub(super) const MENU_WIDTH: f64 = 166.0;
const FIRST_FILTER: usize = 5;

pub(super) struct SavedFilterControls {
    popup: Retained<NSPopUpButton>,
    saved: RefCell<SavedHistoryFilters>,
    _target: Retained<ActionTarget>,
}

impl SavedFilterControls {
    pub(super) fn new(mtm: MainThreadMarker, slot: &Rc<RefCell<Weak<State>>>, content: &NSView, bottom: f64) -> Self {
        let popup = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            cg_rect(Rect::new(PAD, bottom + 4.0, MENU_WIDTH, 30.0)),
            false,
        );
        popup.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinYMargin);
        let slot = slot.clone();
        let target = ActionTarget::new(mtm, move |_| {
            let Some(state) = slot.borrow().upgrade() else { return };
            let menu = &state.saved_filters.popup;
            let index = menu.indexOfSelectedItem();
            // The title remains a command, even after a manual filter change.
            menu.selectItemAtIndex(0);
            if let Ok(index) = usize::try_from(index) {
                state.saved_filter_action(index);
            }
        });
        // SAFETY: the controls retain the target for the window's lifetime.
        unsafe {
            popup.setTarget(Some(&target));
            popup.setAction(Some(ActionTarget::action()));
        }
        content.addSubview(&popup);
        let controls = Self { popup, saved: RefCell::default(), _target: target };
        controls.sync(SavedHistoryFilters::default());
        controls
    }

    fn sync(&self, saved: SavedHistoryFilters) {
        *self.saved.borrow_mut() = saved;
        self.relabel();
    }

    pub(super) fn relabel(&self) {
        let saved = self.saved.borrow();
        let empty = saved.entries().is_empty();
        self.popup.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistorySavedFilters))));
        let help = NSString::from_str(tr(if empty {
            Msg::HistorySavedFiltersEmptyHelp
        } else {
            Msg::HistorySavedFiltersHelp
        }));
        self.popup.setToolTip(Some(&help));
        self.popup.setAccessibilityHelp(Some(&help));
        self.popup.removeAllItems();
        let add = |msg| self.popup.addItemWithTitle(&NSString::from_str(tr(msg)));
        add(if empty { Msg::HistorySavedFiltersEmpty } else { Msg::HistorySavedFilters });
        add(Msg::HistorySaveFilter);
        if !empty {
            add(Msg::HistoryRenameFilter);
            add(Msg::HistoryDeleteFilter);
            add(Msg::HistoryUpdateFilter);
            add_names(&self.popup, &saved);
        }
        self.popup.selectItemAtIndex(0);
    }
}

// AppKit coalesces equivalent titles. Number names in both menus so each
// index always refers to the same entry, even for a name like “Saved Filters”.
fn add_names(popup: &NSPopUpButton, saved: &SavedHistoryFilters) {
    for (i, entry) in saved.entries().iter().enumerate() {
        popup.addItemWithTitle(&NSString::from_str(&format!("{}. {}", i + 1, entry.name)));
    }
}

impl HistoryWindow {
    pub fn set_saved_filters(&self, saved: SavedHistoryFilters) {
        self.state.saved_filters.sync(saved);
    }
}

impl State {
    fn saved_filter_action(self: &Rc<Self>, index: usize) {
        if index >= FIRST_FILTER {
            let filters = self
                .saved_filters
                .saved
                .borrow()
                .entries()
                .get(index - FIRST_FILTER)
                .map(|entry| entry.filters.clone());
            if let Some(filters) = filters {
                let previous = self.item_at(self.focused_index());
                let (now, local_day) = local_clock();
                self.search.borrow_mut().apply_filters(&filters, now, &local_day);
                self.sync_filters(now, local_day, previous);
            }
            return;
        }

        // No RefCell borrow may span a modal dialog and its nested event loop.
        let previous = self.saved_filters.saved.borrow().clone();
        if index > 1 && previous.entries().is_empty() {
            return;
        }
        let mut updated = previous.clone();
        let accepted = match index {
            1 => {
                let filters = self.search.borrow().filters().clone();
                edit_name(self.mtm, "", |name| updated.save(name, filters.clone()))
            }
            2 => {
                let Some(i) = choose(self.mtm, &previous, Msg::HistoryRenameFilter) else { return };
                let Some(entry) = previous.entries().get(i) else { return };
                edit_name(self.mtm, &entry.name, |name| updated.rename(i, name))
            }
            3 => choose(self.mtm, &previous, Msg::HistoryDeleteFilter).is_some_and(|i| updated.delete(i)),
            4 => {
                let filters = self.search.borrow().filters().clone();
                let Some(i) = choose(self.mtm, &previous, Msg::HistoryUpdateFilter) else { return };
                updated.update(i, filters).is_ok()
            }
            _ => return,
        };
        if accepted && updated != previous {
            self.emit(HistoryAction::StoreFilters { previous, updated });
        }
    }
}

fn choose(mtm: MainThreadMarker, saved: &SavedHistoryFilters, command: Msg) -> Option<usize> {
    let alert = NSAlert::new(mtm);
    let (prompt, action) = match command {
        Msg::HistoryDeleteFilter => (Msg::HistoryChooseDeleteFilter, Msg::Delete),
        Msg::HistoryRenameFilter => (Msg::HistoryChooseRenameFilter, Msg::TemplateConfirmRename),
        Msg::HistoryUpdateFilter => {
            alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryUpdateFilterDetail)));
            (Msg::HistoryChooseUpdateFilter, Msg::HistoryConfirmUpdateFilter)
        }
        _ => return None,
    };
    alert.setMessageText(&NSString::from_str(tr(prompt)));
    let popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        cg_rect(Rect::new(0.0, 0.0, 320.0, 28.0)),
        false,
    );
    add_names(&popup, saved);
    popup.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistorySavedFilters))));
    alert.setAccessoryView(Some(&popup));
    alert.window().setInitialFirstResponder(Some(&popup));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    let accept = alert.addButtonWithTitle(&NSString::from_str(tr(action)));
    if command != Msg::HistoryRenameFilter {
        accept.setHasDestructiveAction(true);
        accept.setKeyEquivalent(&NSString::new());
    }
    if alert.runModal() != NSAlertSecondButtonReturn {
        return None;
    }
    usize::try_from(popup.indexOfSelectedItem()).ok().filter(|&i| i < saved.entries().len())
}

fn edit_name(mtm: MainThreadMarker, initial: &str, mut edit: impl FnMut(&str) -> Result<(), FilterNameError>) -> bool {
    let alert = NSAlert::new(mtm);
    let label = NSString::from_str(tr(Msg::HistoryFilterName));
    alert.setMessageText(&label);
    let field = NSTextField::textFieldWithString(&NSString::from_str(initial), mtm);
    field.setFrame(cg_rect(Rect::new(0.0, 0.0, 320.0, 26.0)));
    field.setAccessibilityLabel(Some(&label));
    alert.setAccessoryView(Some(&field));
    alert.window().setInitialFirstResponder(Some(&field));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::Save)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    while alert.runModal() == NSAlertFirstButtonReturn {
        let message = match edit(&field.stringValue().to_string()) {
            Ok(()) => return true,
            Err(FilterNameError::Empty) => Msg::HistoryFilterNameEmpty,
            Err(FilterNameError::Duplicate) => Msg::HistoryFilterNameDuplicate,
            Err(FilterNameError::Missing) => Msg::HistoryFiltersSaveFailed,
        };
        alert.setInformativeText(&NSString::from_str(tr(message)));
    }
    false
}
