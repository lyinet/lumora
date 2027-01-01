//! A persistent filter and a separate editor for the current selection.
use objc2_app_kit::{NSComboBox, NSPopUpButton};

use super::*;

pub(super) struct TagControls {
    filter: Retained<NSPopUpButton>,
    names: RefCell<Vec<String>>,
    field: Retained<NSComboBox>,
    add: Retained<NSButton>,
    remove: Retained<NSButton>,
    _targets: [Retained<ActionTarget>; 3],
}

impl TagControls {
    pub(super) fn new(
        mtm: MainThreadMarker,
        slot: &Rc<RefCell<Weak<State>>>,
        content: &NSView,
        width: f64,
        bottom: f64,
    ) -> Self {
        let pin = NSAutoresizingMaskOptions::ViewMinYMargin;
        let filter_width = 200.0;
        let filter = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            cg_rect(Rect::new(PAD, bottom + 4.0, filter_width, 30.0)),
            false,
        );
        filter.addItemWithTitle(&NSString::from_str(tr(Msg::HistoryAllTags)));
        filter.setEnabled(false);
        filter.setAutoresizingMask(pin);
        let label = NSString::from_str(tr(Msg::HistoryTagFilter));
        filter.setAccessibilityLabel(Some(&label));
        filter.setToolTip(Some(&label));
        let state = slot.clone();
        let filter_target = ActionTarget::new(mtm, move |_| {
            let Some(s) = state.borrow().upgrade() else { return };
            let index = s.tags.filter.indexOfSelectedItem();
            let name = if index > 0 { s.tags.names.borrow().get(index as usize - 1).cloned() } else { None };
            s.search.borrow_mut().set_tag_filter(name.as_deref());
            s.tags.sync(&s.search.borrow());
            s.tags.field.setStringValue(&NSString::from_str(name.as_deref().unwrap_or_default()));
            s.limit.set(PAGE);
            s.rebuild();
        });
        // SAFETY: the controller retains the target for the window's lifetime.
        unsafe {
            filter.setTarget(Some(&filter_target));
            filter.setAction(Some(ActionTarget::action()));
        }
        content.addSubview(&filter);

        let help = NSString::from_str(tr(Msg::HistoryTagHelp));
        let button = |msg, present| {
            let state = slot.clone();
            let target = ActionTarget::new(mtm, move |_| {
                if let Some(s) = state.borrow().upgrade() {
                    s.apply_tag(present);
                }
            });
            // SAFETY: both button targets are retained in _targets.
            let button = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(tr(msg)),
                    Some(&target),
                    Some(ActionTarget::action()),
                    mtm,
                )
            };
            button.setBezelStyle(NSBezelStyle::Push);
            button.setAutoresizingMask(pin | NSAutoresizingMaskOptions::ViewMinXMargin);
            button.setToolTip(Some(&help));
            button.setAccessibilityHelp(Some(&help));
            button.sizeToFit();
            (button, target)
        };
        let (add, add_target) = button(Msg::HistoryAddTag, true);
        let (remove, remove_target) = button(Msg::HistoryRemoveTag, false);
        let mut right = width - PAD;
        for button in [&remove, &add] {
            let w = button.frame().size.width.max(90.0);
            right -= w;
            button.setFrame(cg_rect(Rect::new(right, bottom + 4.0, w, 30.0)));
            right -= 8.0;
        }

        let x = PAD + filter_width + PAD;
        let field =
            NSComboBox::initWithFrame(NSComboBox::alloc(mtm), cg_rect(Rect::new(x, bottom + 6.0, right - x, 26.0)));
        let hint = NSString::from_str(tr(Msg::HistoryTagName));
        field.setPlaceholderString(Some(&hint));
        field.setAccessibilityLabel(Some(&hint));
        field.setAccessibilityHelp(Some(&help));
        field.setToolTip(Some(&help));
        field.setAutoresizingMask(pin | NSAutoresizingMaskOptions::ViewWidthSizable);
        content.addSubview(&field);
        content.addSubview(&add);
        content.addSubview(&remove);
        Self {
            filter,
            names: RefCell::new(Vec::new()),
            field,
            add,
            remove,
            _targets: [filter_target, add_target, remove_target],
        }
    }

    pub(super) fn set_editable(&self, enabled: bool) {
        self.field.setEnabled(enabled);
        self.add.setEnabled(enabled);
        self.remove.setEnabled(enabled);
    }

    pub(super) fn sync(&self, search: &HistorySearch) {
        let names = search.tag_options();
        if *self.names.borrow() == names {
            // Resetting the filters can clear the active tag without changing the menu.
            if search.tag_filter().is_none() {
                self.filter.selectItemAtIndex(0);
            }
            return;
        }
        let draft = self.field.stringValue();
        self.field.removeAllItems();
        self.filter.removeAllItems();
        self.filter.addItemWithTitle(&NSString::from_str(tr(Msg::HistoryAllTags)));
        let mut selected = 0;
        for (i, name) in names.iter().enumerate() {
            // The prefix distinguishes even a literal tag named "All Tags".
            self.filter.addItemWithTitle(&NSString::from_str(&format!("#{name}")));
            if Some(name.as_str()) == search.tag_filter() {
                selected = i as isize + 1;
            }
            // SAFETY: the editable combo accepts NSString values and retains them.
            unsafe { self.field.addItemWithObjectValue(&NSString::from_str(name)) };
        }
        self.field.setStringValue(&draft);
        self.filter.selectItemAtIndex(selected);
        self.filter.setEnabled(!names.is_empty());
        *self.names.borrow_mut() = names;
    }
}

impl State {
    fn apply_tag(&self, present: bool) {
        let input = self.tags.field.stringValue().to_string();
        let name = input.trim();
        if name.is_empty() {
            // SAFETY: the field belongs to this window and is still alive.
            unsafe { self.tags.field.selectText(None) };
            return;
        }
        let paths = self.selected_paths();
        if !paths.is_empty() {
            self.emit(HistoryAction::SetTag { paths, name: name.to_owned(), present });
        }
    }
}
