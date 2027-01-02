//! The tag menu manages the whole library. The buttons act only on checked rows.
use lumora_core::history::tag_name;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSComboBox, NSPopUpButton};

use super::*;

fn tag_commands(can_manage: bool) -> &'static [Msg] {
    if can_manage {
        &[Msg::HistoryRenameTag, Msg::HistoryDeleteTag]
    } else {
        &[]
    }
}

pub(super) struct TagControls {
    filter: Retained<NSPopUpButton>,
    untagged: Retained<NSButton>,
    names: RefCell<Vec<String>>,
    can_manage: Cell<bool>,
    field: Retained<NSComboBox>,
    add: Retained<NSButton>,
    remove: Retained<NSButton>,
    replace: Retained<NSButton>,
    _targets: [Retained<ActionTarget>; 5],
}

impl TagControls {
    pub(super) fn new(
        mtm: MainThreadMarker,
        slot: &Rc<RefCell<Weak<State>>>,
        content: &NSView,
        left: f64,
        width: f64,
        bottom: f64,
    ) -> (Self, f64) {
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

        // Keep this available even when the library has no tag names or hits.
        let state = slot.clone();
        let untagged_target = ActionTarget::new(mtm, move |_| {
            if let Some(s) = state.borrow().upgrade() {
                s.update_untagged(s.tags.untagged.state() == NSControlStateValueOn);
            }
        });
        // SAFETY: the controller retains the target for the window's lifetime.
        let untagged = unsafe {
            NSButton::checkboxWithTitle_target_action(
                &NSString::from_str(tr(Msg::HistoryUntagged)),
                Some(&untagged_target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        let untagged_x = left + filter_width + 10.0;
        let untagged_w = localized_button_width(&untagged, Msg::HistoryUntagged);
        untagged.setFrame(cg_rect(Rect::new(untagged_x, bottom + 6.0, untagged_w, 26.0)));
        untagged.setAutoresizingMask(pin);
        content.addSubview(&untagged);

        let button = |msg, action: fn(&Rc<State>)| {
            let state = slot.clone();
            let target = ActionTarget::new(mtm, move |_| {
                if let Some(s) = state.borrow().upgrade() {
                    action(&s);
                }
            });
            // SAFETY: all button targets are retained in _targets.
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
        let (add, add_target) = button(Msg::HistoryAddTag, |s| s.apply_tag(true));
        let (remove, remove_target) = button(Msg::HistoryRemoveTag, |s| s.apply_tag(false));
        let (replace, replace_target) = button(Msg::HistoryReplaceTag, State::replace_tag);
        let mut right = width - PAD;
        for (button, title) in
            [(&replace, Msg::HistoryReplaceTag), (&remove, Msg::HistoryRemoveTag), (&add, Msg::HistoryAddTag)]
        {
            let w = localized_button_width(button, title).max(90.0);
            right -= w;
            button.setFrame(cg_rect(Rect::new(right, bottom + 4.0, w, 30.0)));
            right -= 8.0;
        }

        let x = untagged_x + untagged_w + 10.0;
        // Leave room to type a tag at the minimum window width.
        let min_width = x + 120.0 + (width - right);
        let field =
            NSComboBox::initWithFrame(NSComboBox::alloc(mtm), cg_rect(Rect::new(x, bottom + 6.0, right - x, 26.0)));
        field.setAutoresizingMask(pin | NSAutoresizingMaskOptions::ViewWidthSizable);
        content.addSubview(&field);
        content.addSubview(&add);
        content.addSubview(&remove);
        content.addSubview(&replace);
        let controls = Self {
            filter,
            untagged,
            names: RefCell::new(Vec::new()),
            can_manage: Cell::new(false),
            field,
            add,
            remove,
            replace,
            _targets: [filter_target, untagged_target, add_target, remove_target, replace_target],
        };
        controls.set_labels();
        controls.filter.addItemWithTitle(&NSString::from_str(tr(Msg::HistoryAllTags)));
        controls.set_editable(false);
        (controls, min_width)
    }

    pub(super) fn set_editable(&self, loaded: bool) {
        // Keep empty-state guidance reachable even with no matches or checks.
        self.field.setEnabled(loaded);
        self.add.setEnabled(loaded);
        self.remove.setEnabled(loaded);
        self.replace.setEnabled(loaded);
    }

    pub(super) fn follow_change(&self, change: &TagChange) {
        let draft = self.field.stringValue().to_string();
        if draft == change.from || draft.trim() == change.from {
            self.field.setStringValue(&NSString::from_str(change.to.as_deref().unwrap_or_default()));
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
        self.untagged.setTitle(&NSString::from_str(tr(Msg::HistoryUntagged)));
        let help = NSString::from_str(tr(Msg::HistoryUntaggedHelp));
        self.untagged.setToolTip(Some(&help));
        self.untagged.setAccessibilityHelp(Some(&help));
        let hint = NSString::from_str(tr(Msg::HistoryTagName));
        self.field.setPlaceholderString(Some(&hint));
        self.field.setAccessibilityLabel(Some(&hint));
        let help = NSString::from_str(tr(Msg::HistoryTagHelp));
        self.field.setAccessibilityHelp(Some(&help));
        self.field.setToolTip(Some(&help));
        for (button, title) in [
            (&self.add, Msg::HistoryAddTag),
            (&self.remove, Msg::HistoryRemoveTag),
            (&self.replace, Msg::HistoryReplaceTag),
        ] {
            button.setTitle(&NSString::from_str(tr(title)));
            button.setToolTip(Some(&help));
            button.setAccessibilityHelp(Some(&help));
        }
    }

    pub(super) fn sync(&self, search: &HistorySearch) {
        self.update_menu(search, false);
    }

    fn update_menu(&self, search: &HistorySearch, force: bool) {
        self.untagged.setState(if search.filters().untagged_only {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        let (names, can_manage) = search.tag_menu();
        let commands = tag_commands(can_manage);
        let selected = search
            .tag_filter()
            .and_then(|tag| names.binary_search_by(|s| s.as_str().cmp(tag)).ok())
            .map_or(0, |i| (i + 1 + commands.len()) as isize);
        if !force && self.can_manage.get() == can_manage && *self.names.borrow() == names {
            self.filter.selectItemAtIndex(selected);
            return;
        }
        self.can_manage.set(can_manage);
        let mut draft = self.field.stringValue().to_string();
        // A vanished literal must not turn into a different tag on a repeat
        // click. Leave ordinary drafts (including newly typed padding) alone.
        if draft != draft.trim()
            && self.names.borrow().binary_search(&draft).is_ok()
            && names.binary_search(&draft).is_err()
        {
            draft.clear();
        }
        self.field.removeAllItems();
        self.filter.removeAllItems();
        self.filter.addItemWithTitle(&NSString::from_str(tr(Msg::HistoryAllTags)));
        for &command in commands {
            self.filter.addItemWithTitle(&NSString::from_str(tr(command)));
        }
        for (i, name) in names.iter().enumerate() {
            // AppKit coalesces equivalent titles. Keep distinct literal names addressable.
            self.filter.addItemWithTitle(&NSString::from_str(&format!("{}. #{name}", i + 1)));
            // SAFETY: the editable combo accepts NSString values and retains them.
            unsafe { self.field.addItemWithObjectValue(&NSString::from_str(name)) };
        }
        self.field.setStringValue(&NSString::from_str(&draft));
        self.filter.selectItemAtIndex(selected);
        self.filter.setEnabled(!names.is_empty());
        *self.names.borrow_mut() = names;
    }
}

impl State {
    fn organize_commands() -> [Msg; 39] {
        [
            Msg::HistoryOrganize,
            Msg::ProjectMenu,
            Msg::InboxMenu,
            Msg::MetadataMenu,
            Msg::HistoryEditDetails,
            Msg::HistoryRenameScreenshots,
            Msg::HistoryRenameUndo,
            Msg::HistoryPalette,
            Msg::HistoryWatermark,
            Msg::HistoryCollage,
            Msg::HistoryLongImage,
            Msg::HistoryMask,
            Msg::HistoryNear,
            Msg::CleanupMenu,
            Msg::CleanupUndo,
            Msg::HistoryReview,
            Msg::HistoryTranslate,
            Msg::HistoryTable,
            Msg::WorkbenchMenu,
            Msg::HistoryEntities,
            Msg::HistoryOcrReplace,
            Msg::HistoryOcrReplaceUndo,
            Msg::HistoryExportPackage,
            Msg::HistoryInvertSelection,
            Msg::HistoryCheckUntagged,
            Msg::HistoryClearCheckedTags,
            Msg::HistoryBackup,
            Msg::HistoryRestore,
            Msg::HistoryArchiveRules,
            Msg::HistoryArchiveView,
            Msg::HistoryArchiveRestore,
            Msg::HistoryStatistics,
            Msg::AuditMenu,
            Msg::AuditUndo,
            Msg::HistoryIntegrity,
            Msg::HistoryExportNotes,
            Msg::TagRulesMenu,
            Msg::TagRulesUndo,
            Msg::TimelineMenu,
        ]
    }

    pub(super) fn configure_organize(&self) {
        self.organize_menu.removeAllItems();
        let archive = self.search.borrow().in_archive();
        for msg in Self::organize_commands() {
            let msg = match msg {
                Msg::HistoryArchiveView if archive => Msg::HistoryArchiveExit,
                Msg::HistoryOrganize if archive => Msg::HistoryArchiveLabel,
                _ => msg,
            };
            self.organize_menu.addItemWithTitle(&NSString::from_str(tr(msg)));
        }
        self.organize_menu.selectItemAtIndex(0);
        self.organize_menu.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistoryOrganize))));
        let help = NSString::from_str(tr(Msg::HistoryOrganizeHelp));
        self.organize_menu.setToolTip(Some(&help));
        self.organize_menu.setAccessibilityHelp(Some(&help));
    }

    pub(super) fn organize(self: &Rc<Self>) {
        let index = self.organize_menu.indexOfSelectedItem();
        self.organize_menu.selectItemAtIndex(0);
        if self.loading.get() || index <= 0 {
            return;
        }
        let Some(&command) = Self::organize_commands().get(index as usize) else { return };
        // Restore must be reachable even in an empty library.
        match command {
            Msg::HistoryRenameScreenshots => return self.rename_screenshots(),
            Msg::HistoryRenameUndo => return self.emit(HistoryAction::UndoRename),
            Msg::InboxMenu => return self.emit(HistoryAction::ScreenshotInbox),
            Msg::MetadataMenu => {
                self.refresh_overview();
                let selection = self.search.borrow().checked_metadata();
                return self.emit(HistoryAction::InspectMetadata(selection));
            }
            Msg::ProjectMenu => {
                self.refresh_overview();
                let checked = self
                    .search
                    .borrow()
                    .checked_items()
                    .filter(|row| row.kind == ItemKind::Screenshot)
                    .map(|row| row.path.clone())
                    .collect();
                return self.emit(HistoryAction::ProjectWorkspace(checked));
            }
            Msg::TagRulesMenu => return self.emit(HistoryAction::AutoTagRules),
            Msg::TagRulesUndo => return self.emit(HistoryAction::UndoAutoTags),
            Msg::HistoryPalette => {
                self.refresh_overview();
                let path = self.search.borrow().checked_color_source();
                return self.emit(HistoryAction::PickColors(path));
            }
            Msg::HistoryWatermark => {
                self.refresh_overview();
                let selection = self.search.borrow().checked_watermark();
                return self.emit(HistoryAction::WatermarkScreenshots(selection));
            }
            Msg::HistoryCollage => {
                self.refresh_overview();
                let selection = self.search.borrow().checked_collage();
                return self.emit(HistoryAction::CompareScreenshots(selection));
            }
            Msg::HistoryLongImage => {
                self.refresh_overview();
                let selection = self.search.borrow().checked_long_image();
                return self.emit(HistoryAction::StitchScreenshots(selection));
            }
            Msg::HistoryMask => {
                self.refresh_overview();
                let selection = self.search.borrow().checked_mask();
                return self.emit(HistoryAction::MaskScreenshots(selection));
            }
            Msg::HistoryNear => return self.emit(HistoryAction::FindNearDuplicates),
            Msg::CleanupMenu => return self.emit(HistoryAction::CleanupSimilar),
            Msg::CleanupUndo => return self.emit(HistoryAction::UndoSimilarCleanup),
            Msg::HistoryReview | Msg::HistoryTranslate | Msg::HistoryTable | Msg::WorkbenchMenu | Msg::TimelineMenu => {
                self.refresh_overview();
                let path = self
                    .search
                    .borrow()
                    .ocr_selection()
                    .filter(|paths| paths.len() == 1)
                    .and_then(|paths| paths.iter().next().cloned());
                return self.emit(match command {
                    Msg::TimelineMenu => HistoryAction::WindowTimeline(path),
                    Msg::WorkbenchMenu => HistoryAction::OcrWorkbench(path),
                    Msg::HistoryReview => HistoryAction::ReviewOcrWords(path),
                    Msg::HistoryTranslate => HistoryAction::TranslateOcr(path),
                    _ => HistoryAction::ReviewOcrTable(path),
                });
            }
            Msg::HistoryEntities | Msg::HistoryOcrReplace => {
                self.refresh_overview();
                let checked = self.search.borrow().checked_ocr();
                return self.emit(if command == Msg::HistoryEntities {
                    HistoryAction::ExtractEntities(checked)
                } else {
                    HistoryAction::ReplaceCheckedOcr(checked)
                });
            }
            Msg::HistoryOcrReplaceUndo => return self.emit(HistoryAction::UndoOcrReplace),
            Msg::AuditMenu => return self.emit(HistoryAction::AuditLibrary),
            Msg::AuditUndo => return self.emit(HistoryAction::UndoAudit),
            Msg::HistoryIntegrity => return self.emit(HistoryAction::CheckIntegrity),
            Msg::HistoryExportNotes => return self.emit(HistoryAction::ExportNotes),
            Msg::HistoryStatistics => return self.emit(HistoryAction::LibraryStatistics),
            Msg::HistoryBackup => return self.emit(HistoryAction::BackupIndex),
            Msg::HistoryRestore => return self.emit(HistoryAction::RestoreIndex),
            Msg::HistoryArchiveRules => return self.emit(HistoryAction::ArchiveRules),
            Msg::HistoryArchiveView => {
                let archive = !self.search.borrow().in_archive();
                self.search.borrow_mut().set_archive(archive);
                self.configure_organize();
                let (now, local_day) = local_clock();
                self.sync_filters(now, local_day, None);
                return;
            }
            Msg::HistoryArchiveRestore => {
                self.refresh_overview();
                let targets = self.search.borrow().restore_checked();
                return self.emit(if targets.count() == 0 {
                    HistoryAction::TagHint(Msg::HistoryArchiveCheck)
                } else {
                    HistoryAction::RestoreArchived(targets)
                });
            }
            _ => {}
        }
        self.refresh_overview();
        let search = self.search.borrow();
        if !search.has_items() || search.is_empty() {
            let msg = if search.has_items() { Msg::HistoryNoFilterMatches } else { Msg::HistoryOverviewNoLibrary };
            drop(search);
            self.emit(HistoryAction::TagHint(msg));
            return;
        }
        if command == Msg::HistoryExportPackage {
            let package = search.screenshot_package();
            drop(search);
            self.emit(HistoryAction::ExportPackage(package));
            return;
        }
        if command == Msg::HistoryEditDetails {
            let mut checked = search.checked_items();
            let target =
                checked.next().filter(|_| checked.next().is_none()).map(|item| (item.file_name(), item.edit_details()));
            drop(checked);
            drop(search);
            let Some((name, mut edit)) = target else {
                self.emit(HistoryAction::TagHint(Msg::HistoryDetailsOne));
                return;
            };
            let Some((title, note)) = self.prompt_details(&name, &edit.previous) else { return };
            edit.updated.title = title.trim().into();
            edit.updated.note = note.trim().into();
            if edit.updated != edit.previous {
                self.emit(HistoryAction::EditDetails(edit));
            }
            return;
        }
        if command == Msg::HistoryClearCheckedTags {
            let selected = !search.selected().is_empty();
            let targets = search.checked_tag_removal();
            drop(search);
            let count = targets.item_count();
            if count == 0 {
                let msg = if selected { Msg::HistoryClearTagsUntagged } else { Msg::HistoryClearTagsNone };
                self.emit(HistoryAction::TagHint(msg));
                return;
            }
            // The modal loop may change the search, selection or indexed tags.
            let title = trf(Msg::HistoryClearTagsTitle, &[&count]);
            if self.confirm_tag_change(&title, tr(Msg::HistoryClearTagsDetail), Msg::HistoryConfirmClearTags) {
                self.emit(HistoryAction::ClearCheckedTags(targets));
            }
            return;
        }
        drop(search);
        if command == Msg::HistoryInvertSelection {
            self.search.borrow_mut().invert_selection();
        } else if !self.search.borrow_mut().select_untagged() {
            self.emit(HistoryAction::TagHint(Msg::HistoryCheckUntaggedNone));
            return;
        }
        self.sync_checks();
    }

    fn prompt_details(&self, name: &str, current: &lumora_core::history::HistoryDetails) -> Option<(String, String)> {
        let alert = NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str(&trf(Msg::HistoryDetailsTitle, &[&name])));
        alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryDetailsHelp)));
        let form = NSView::initWithFrame(NSView::alloc(self.mtm), cg_rect(Rect::new(0.0, 0.0, 380.0, 132.0)));
        let field = |key, value: &str, y: f64, height: f64| {
            let text = NSString::from_str(tr(key));
            let label = NSTextField::labelWithString(&text, self.mtm);
            label.setFrame(cg_rect(Rect::new(0.0, y + height + 3.0, 380.0, 18.0)));
            form.addSubview(&label);
            let input = NSTextField::textFieldWithString(&NSString::from_str(value), self.mtm);
            input.setAccessibilityLabel(Some(&text));
            input.setFrame(cg_rect(Rect::new(0.0, y, 380.0, height)));
            form.addSubview(&input);
            input
        };
        let title = field(Msg::HistoryCustomTitle, &current.title, 84.0, 26.0);
        let note = field(Msg::HistoryNote, &current.note, 0.0, 56.0);
        alert.setAccessoryView(Some(&form));
        alert.window().setInitialFirstResponder(Some(&title));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::Save)));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
        (alert.runModal() == NSAlertFirstButtonReturn)
            .then(|| (title.stringValue().to_string(), note.stringValue().to_string()))
    }

    fn update_untagged(self: &Rc<Self>, enabled: bool) {
        self.search.borrow_mut().set_untagged_only(enabled);
        self.tags.sync(&self.search.borrow());
        self.limit.set(PAGE);
        self.rebuild();
    }

    fn choose_tag(self: &Rc<Self>, index: usize) {
        let commands = tag_commands(self.tags.can_manage.get());
        let name = if index == 0 {
            None
        } else if let Some(&command) = commands.get(index - 1) {
            // Restore the prior filter before AppKit enters a nested event loop.
            self.tags.sync(&self.search.borrow());
            return match command {
                Msg::HistoryRenameTag => self.rename_tag(),
                Msg::HistoryDeleteTag => self.delete_tag(),
                _ => unreachable!(),
            };
        } else {
            let Some(name) = self.tags.names.borrow().get(index - 1 - commands.len()).cloned() else { return };
            Some(name)
        };
        self.search.borrow_mut().select_tag_filter(name.as_deref());
        self.tags.sync(&self.search.borrow());
        self.tags.field.setStringValue(&NSString::from_str(name.as_deref().unwrap_or_default()));
        self.limit.set(PAGE);
        self.rebuild();
    }

    fn tag_source(&self, names: &[String], label: Msg, y: f64) -> Retained<NSPopUpButton> {
        let source = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(self.mtm),
            cg_rect(Rect::new(0.0, y, 340.0, 28.0)),
            false,
        );
        source.setAccessibilityLabel(Some(&NSString::from_str(tr(label))));
        for (i, name) in names.iter().enumerate() {
            source.addItemWithTitle(&NSString::from_str(&format!("{}. #{name}", i + 1)));
        }
        let search = self.search.borrow();
        let selected = search.tag_filter().and_then(|tag| names.binary_search_by(|s| s.as_str().cmp(tag)).ok());
        source.selectItemAtIndex(selected.unwrap_or(0) as isize);
        source
    }

    fn tag_destination(&self, names: &[String]) -> Retained<NSComboBox> {
        let field = NSComboBox::initWithFrame(NSComboBox::alloc(self.mtm), cg_rect(Rect::new(0.0, 2.0, 340.0, 26.0)));
        let hint = NSString::from_str(tr(Msg::HistoryTagDestination));
        field.setPlaceholderString(Some(&hint));
        field.setAccessibilityLabel(Some(&hint));
        for name in names {
            // SAFETY: the combo box retains each NSString value.
            unsafe { field.addItemWithObjectValue(&NSString::from_str(name)) };
        }
        field
    }

    fn rename_tag(&self) {
        // No search or menu borrow may span either modal alert.
        let names = self.search.borrow().library_tags();
        if names.is_empty() {
            return;
        }
        let mtm = self.mtm;
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(tr(Msg::HistoryRenameTagTitle)));
        alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryRenameTagHelp)));
        let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, 340.0, 68.0)));
        let source = self.tag_source(&names, Msg::HistoryTagSource, 36.0);
        let field = self.tag_destination(&names);
        form.addSubview(&source);
        form.addSubview(&field);
        alert.setAccessoryView(Some(&form));
        alert.window().setInitialFirstResponder(Some(&field));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::Save)));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
        while alert.runModal() == NSAlertFirstButtonReturn {
            let Some(from) = names.get(source.indexOfSelectedItem() as usize) else { return };
            let draft = field.stringValue().to_string();
            match rename_action(&names, from, &draft, |to| {
                let detail = format!("#{from} → #{to}\n\n{}", tr(Msg::HistoryMergeTagHelp));
                self.confirm_tag_change(tr(Msg::HistoryMergeTagTitle), &detail, Msg::HistoryMergeTag)
            }) {
                Ok(Some(action)) => return self.emit(action),
                Ok(None) => return,
                Err(error) => alert.setInformativeText(&NSString::from_str(tr(error))),
            }
        }
    }

    fn delete_tag(&self) {
        // Freeze the actual names before opening either dialog. A saved filter
        // for a missing tag may be in the filter menu, never in this picker.
        let names = self.search.borrow().library_tags();
        if names.is_empty() {
            return;
        }
        let Some(name) = self.choose_tag_to_delete(&names).and_then(|i| names.get(i)) else { return };
        let title = trf(Msg::HistoryDeleteTagTitle, &[name]);
        if self.confirm_tag_change(&title, tr(Msg::HistoryDeleteTagHelp), Msg::HistoryConfirmDeleteTag) {
            self.emit(HistoryAction::DeleteTag { name: name.clone() });
        }
    }

    fn choose_tag_to_delete(&self, names: &[String]) -> Option<usize> {
        let alert = NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str(tr(Msg::HistoryChooseDeleteTag)));
        let source = self.tag_source(names, Msg::HistoryChooseDeleteTag, 0.0);
        alert.setAccessoryView(Some(&source));
        alert.window().setInitialFirstResponder(Some(&source));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ChoosePrompt)));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
        if alert.runModal() != NSAlertFirstButtonReturn {
            return None;
        }
        usize::try_from(source.indexOfSelectedItem()).ok()
    }

    fn confirm_tag_change(&self, title: &str, detail: &str, action: Msg) -> bool {
        let alert = NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(detail));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
        let confirm = alert.addButtonWithTitle(&NSString::from_str(tr(action)));
        confirm.setHasDestructiveAction(true);
        confirm.setKeyEquivalent(&NSString::new());
        alert.runModal() == NSAlertSecondButtonReturn
    }

    fn choose_replacement(&self, from: &str) -> Option<String> {
        let mut names = self.search.borrow().library_tags();
        names.retain(|name| name != from);
        let field = self.tag_destination(&names);
        let alert = NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str(&trf(Msg::HistoryReplaceTagTitle, &[&from])));
        alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryReplaceTagHelp)));
        alert.setAccessoryView(Some(&field));
        alert.window().setInitialFirstResponder(Some(&field));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryConfirmReplaceTag)));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
        while alert.runModal() == NSAlertFirstButtonReturn {
            let draft = field.stringValue().to_string();
            match replacement_name(from, &draft) {
                Ok(to) => return Some(to.to_owned()),
                Err(error) => alert.setInformativeText(&NSString::from_str(tr(error))),
            }
        }
        None
    }

    fn checked_tag(self: &Rc<Self>, adding: bool) -> Option<(String, Vec<PathBuf>)> {
        if self.loading.get() {
            return None;
        }
        let hint = |add, edit| {
            self.emit(HistoryAction::TagHint(if adding { add } else { edit }));
            None
        };
        // A relative date filter can expire between refreshes.
        self.refresh_overview();
        if self.search.borrow().is_empty() {
            return hint(Msg::HistoryTagNoMatches, Msg::HistoryTagEditNoMatches);
        }
        if self.search.borrow().selected().is_empty() {
            return hint(Msg::HistoryTagNone, Msg::HistoryTagEditNone);
        }
        let input = self.tags.field.stringValue().to_string();
        let trimmed = input.trim();
        if trimmed.is_empty() {
            // SAFETY: the field belongs to this window and is still alive.
            unsafe { self.tags.field.selectText(None) };
            return hint(Msg::HistoryTagEmpty, Msg::HistoryTagEditEmpty);
        }
        // Prefer an exact source offered by the picker over a similarly
        // spelled tag. Only free-form input should need trimming.
        let name = if !adding && input != trimmed && self.tags.names.borrow().binary_search(&input).is_ok() {
            input.as_str()
        } else {
            trimmed
        };
        let paths = if adding {
            self.search.borrow().selected_paths_missing_tag(name)
        } else {
            self.search.borrow().selected_paths_with_tag(name)
        };
        if paths.is_empty() {
            return hint(Msg::HistoryTagUnchanged, Msg::HistoryTagNotPresent);
        }
        Some((name.to_owned(), paths))
    }

    fn apply_tag(self: &Rc<Self>, present: bool) {
        let Some((name, paths)) = self.checked_tag(present) else { return };
        self.emit(HistoryAction::SetTag { paths, name, present });
    }

    fn replace_tag(self: &Rc<Self>) {
        // Freeze the filtered selection before entering AppKit's nested event loop.
        let Some((from, paths)) = self.checked_tag(false) else { return };
        let Some(to) = self.choose_replacement(&from) else { return };
        self.emit(HistoryAction::ReplaceTag { paths, from, to });
    }
}

fn replacement_name<'a>(from: &str, draft: &'a str) -> Result<&'a str, Msg> {
    tag_name(draft).ok().filter(|&name| name != from).ok_or(Msg::HistoryTagInvalid)
}

fn rename_action(
    names: &[String],
    from: &str,
    draft: &str,
    confirm: impl FnOnce(&str) -> bool,
) -> Result<Option<HistoryAction>, Msg> {
    let to = replacement_name(from, draft)?;
    let merge = names.binary_search_by(|s| s.as_str().cmp(to)).is_ok();
    if merge && !confirm(to) {
        return Ok(None);
    }
    Ok(Some(HistoryAction::RenameTag { from: from.to_owned(), to: to.to_owned(), merge }))
}
