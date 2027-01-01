//! The tag menu manages the whole library. Add and Remove act only on checked rows.
use lumora_core::history::tag_name;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSComboBox, NSPopUpButton};

use super::*;

pub(super) struct TagControls {
    filter: Retained<NSPopUpButton>,
    names: RefCell<Vec<String>>,
    can_rename: Cell<bool>,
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
        left: f64,
        width: f64,
        bottom: f64,
    ) -> Self {
        let pin = NSAutoresizingMaskOptions::ViewMinYMargin;
        let filter_width = 166.0;
        let filter = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            cg_rect(Rect::new(left, bottom + 4.0, filter_width, 30.0)),
            false,
        );
        filter.setEnabled(false);
        filter.setAutoresizingMask(pin);
        let state = slot.clone();
        let filter_target = ActionTarget::new(mtm, move |_| {
            let Some(s) = state.borrow().upgrade() else { return };
            if let Ok(index) = usize::try_from(s.tags.filter.indexOfSelectedItem()) {
                s.choose_tag(index);
            }
        });
        // SAFETY: the controller retains the target for the window's lifetime.
        unsafe {
            filter.setTarget(Some(&filter_target));
            filter.setAction(Some(ActionTarget::action()));
        }
        content.addSubview(&filter);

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
            (button, target)
        };
        let (add, add_target) = button(Msg::HistoryAddTag, true);
        let (remove, remove_target) = button(Msg::HistoryRemoveTag, false);
        let mut right = width - PAD;
        for (button, title) in [(&remove, Msg::HistoryRemoveTag), (&add, Msg::HistoryAddTag)] {
            let w = localized_button_width(button, title).max(90.0);
            right -= w;
            button.setFrame(cg_rect(Rect::new(right, bottom + 4.0, w, 30.0)));
            right -= 8.0;
        }

        let x = left + filter_width + 10.0;
        let field =
            NSComboBox::initWithFrame(NSComboBox::alloc(mtm), cg_rect(Rect::new(x, bottom + 6.0, right - x, 26.0)));
        field.setAutoresizingMask(pin | NSAutoresizingMaskOptions::ViewWidthSizable);
        content.addSubview(&field);
        content.addSubview(&add);
        content.addSubview(&remove);
        let controls = Self {
            filter,
            names: RefCell::new(Vec::new()),
            can_rename: Cell::new(false),
            field,
            add,
            remove,
            _targets: [filter_target, add_target, remove_target],
        };
        controls.set_labels();
        controls.filter.addItemWithTitle(&NSString::from_str(tr(Msg::HistoryAllTags)));
        controls.set_editable(false);
        controls
    }

    pub(super) fn set_editable(&self, enabled: bool) {
        self.field.setEnabled(enabled);
        self.add.setEnabled(enabled);
        self.remove.setEnabled(enabled);
    }

    pub(super) fn follow_rename(&self, from: &str, to: &str) {
        if self.field.stringValue().to_string().trim() == from {
            self.field.setStringValue(&NSString::from_str(to));
        }
    }

    pub(super) fn relabel(&self, search: &HistorySearch) {
        self.set_labels();
        self.update_menu(search, true);
    }

    fn set_labels(&self) {
        let label = NSString::from_str(tr(Msg::HistoryTagFilter));
        self.filter.setAccessibilityLabel(Some(&label));
        self.filter.setToolTip(Some(&label));
        let hint = NSString::from_str(tr(Msg::HistoryTagName));
        self.field.setPlaceholderString(Some(&hint));
        self.field.setAccessibilityLabel(Some(&hint));
        let help = NSString::from_str(tr(Msg::HistoryTagHelp));
        self.field.setAccessibilityHelp(Some(&help));
        self.field.setToolTip(Some(&help));
        for (button, title) in [(&self.add, Msg::HistoryAddTag), (&self.remove, Msg::HistoryRemoveTag)] {
            button.setTitle(&NSString::from_str(tr(title)));
            button.setToolTip(Some(&help));
            button.setAccessibilityHelp(Some(&help));
        }
    }

    pub(super) fn sync(&self, search: &HistorySearch) {
        self.update_menu(search, false);
    }

    fn update_menu(&self, search: &HistorySearch, force: bool) {
        let (names, command) = search.tag_menu();
        let selected = search
            .tag_filter()
            .and_then(|tag| names.binary_search_by(|s| s.as_str().cmp(tag)).ok())
            .map_or(0, |i| (i + 1 + usize::from(command)) as isize);
        if !force && self.can_rename.get() == command && *self.names.borrow() == names {
            self.filter.selectItemAtIndex(selected);
            return;
        }
        self.can_rename.set(command);
        let draft = self.field.stringValue();
        self.field.removeAllItems();
        self.filter.removeAllItems();
        self.filter.addItemWithTitle(&NSString::from_str(tr(Msg::HistoryAllTags)));
        if command {
            self.filter.addItemWithTitle(&NSString::from_str(tr(Msg::HistoryRenameTag)));
        }
        for (i, name) in names.iter().enumerate() {
            // AppKit coalesces equivalent titles. Keep distinct literal names addressable.
            self.filter.addItemWithTitle(&NSString::from_str(&format!("{}. #{name}", i + 1)));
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
    fn choose_tag(self: &Rc<Self>, index: usize) {
        let command = self.tags.can_rename.get();
        if command && index == 1 {
            // Restore the prior filter before AppKit enters a nested event loop.
            self.tags.sync(&self.search.borrow());
            self.rename_tag();
            return;
        }
        let name = if index == 0 {
            None
        } else {
            let Some(name) = self.tags.names.borrow().get(index - 1 - usize::from(command)).cloned() else { return };
            Some(name)
        };
        self.search.borrow_mut().set_tag_filter(name.as_deref());
        self.tags.sync(&self.search.borrow());
        self.tags.field.setStringValue(&NSString::from_str(name.as_deref().unwrap_or_default()));
        self.limit.set(PAGE);
        self.rebuild();
    }

    fn rename_tag(&self) {
        // No search or menu borrow may span either modal alert.
        let (names, active) = {
            let search = self.search.borrow();
            (search.library_tags(), search.tag_filter().map(str::to_owned))
        };
        if names.is_empty() {
            return;
        }
        let mtm = self.mtm;
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(tr(Msg::HistoryRenameTagTitle)));
        alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryRenameTagHelp)));
        let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, 340.0, 68.0)));
        let source = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            cg_rect(Rect::new(0.0, 36.0, 340.0, 28.0)),
            false,
        );
        let field = NSComboBox::initWithFrame(NSComboBox::alloc(mtm), cg_rect(Rect::new(0.0, 2.0, 340.0, 26.0)));
        source.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistoryTagSource))));
        let hint = NSString::from_str(tr(Msg::HistoryTagDestination));
        field.setPlaceholderString(Some(&hint));
        field.setAccessibilityLabel(Some(&hint));
        for (i, name) in names.iter().enumerate() {
            source.addItemWithTitle(&NSString::from_str(&format!("{}. #{name}", i + 1)));
            // SAFETY: the combo box retains each NSString value.
            unsafe { field.addItemWithObjectValue(&NSString::from_str(name)) };
        }
        let selected = active.and_then(|name| names.binary_search(&name).ok()).unwrap_or(0);
        source.selectItemAtIndex(selected as isize);
        form.addSubview(&source);
        form.addSubview(&field);
        alert.setAccessoryView(Some(&form));
        alert.window().setInitialFirstResponder(Some(&field));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::Save)));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
        while alert.runModal() == NSAlertFirstButtonReturn {
            let Some(from) = names.get(source.indexOfSelectedItem() as usize) else { return };
            let draft = field.stringValue().to_string();
            match rename_action(&names, from, &draft, |to| confirm_merge(mtm, from, to)) {
                Ok(Some(action)) => return self.emit(action),
                Ok(None) => return,
                Err(error) => alert.setInformativeText(&NSString::from_str(tr(error))),
            }
        }
    }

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

fn rename_action(
    names: &[String],
    from: &str,
    draft: &str,
    confirm: impl FnOnce(&str) -> bool,
) -> Result<Option<HistoryAction>, Msg> {
    let to = tag_name(draft).ok().filter(|&name| name != from).ok_or(Msg::HistoryTagInvalid)?;
    let merge = names.binary_search_by(|s| s.as_str().cmp(to)).is_ok();
    if merge && !confirm(to) {
        return Ok(None);
    }
    Ok(Some(HistoryAction::RenameTag { from: from.to_owned(), to: to.to_owned(), merge }))
}

fn confirm_merge(mtm: MainThreadMarker, from: &str, to: &str) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryMergeTagTitle)));
    let detail = format!("#{from} → #{to}\n\n{}", tr(Msg::HistoryMergeTagHelp));
    alert.setInformativeText(&NSString::from_str(&detail));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    let merge = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryMergeTag)));
    merge.setHasDestructiveAction(true);
    merge.setKeyEquivalent(&NSString::new());
    alert.runModal() == NSAlertSecondButtonReturn
}
