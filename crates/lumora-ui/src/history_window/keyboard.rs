//! Window-local shortcuts and native focus for the history thumbnails.
use objc2_app_kit::{
    NSButtonType, NSCellImagePosition, NSControl, NSEvent, NSEventModifierFlags as Flags, NSEventType,
    NSTextInputClient, NSTextView,
};

use super::*;
use crate::history_keys::{self, Command, Key};

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LumoraHistoryContent"]
    #[ivars = RefCell<Weak<State>>]
    pub(super) struct Content;

    unsafe impl NSObjectProtocol for Content {}

    impl Content {
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            let handled = self.ivars().borrow().upgrade().is_some_and(|state| state.shortcut(event));
            // SAFETY: preserve normal routing to child controls and the main menu.
            handled || unsafe { msg_send![super(self), performKeyEquivalent: event] }
        }
    }
);

impl Content {
    pub(super) fn new(mtm: MainThreadMarker, frame: CGRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(Weak::new()));
        // SAFETY: NSView's designated initialiser.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

struct ThumbnailIvars {
    state: Weak<State>,
    index: usize,
}

define_class!(
    /// Keep native button semantics (including VoiceOver Press) while
    /// allowing keyboard focus without the system-wide Tab preference.
    #[unsafe(super(NSButton, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LumoraHistoryThumbnail"]
    #[ivars = ThumbnailIvars]
    struct Thumbnail;

    unsafe impl NSObjectProtocol for Thumbnail {}

    impl Thumbnail {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            // SAFETY: let NSButton install its normal focus state first.
            let ok: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if ok {
                self.highlight_focus(true);
                // SAFETY: the returned cell is retained while scrolling it on the main thread.
                if let Some(cell) = unsafe { self.superview() } {
                    cell.scrollRectToVisible(cell.bounds());
                }
            }
            ok
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            // SAFETY: forward the focus change to NSButton.
            let ok: bool = unsafe { msg_send![super(self), resignFirstResponder] };
            if ok {
                self.highlight_focus(false);
            }
            ok
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if !event.modifierFlags().intersects(Flags::Command | Flags::Control | Flags::Option | Flags::Shift) {
                if let Some(state) = self.ivars().state.upgrade() {
                    if state.tile_key(self.ivars().index, event) {
                        return;
                    }
                }
            }
            // SAFETY: preserve Tab, Esc, assistive shortcuts and other commands.
            unsafe { msg_send![super(self), keyDown: event] }
        }
    }
);

impl Thumbnail {
    fn highlight_focus(&self, active: bool) {
        if let Some(layer) = self.layer() {
            let color = if active { NSColor::keyboardFocusIndicatorColor() } else { NSColor::separatorColor() };
            layer.setBorderColor(Some(&color.CGColor()));
            layer.setBorderWidth(if active { 3.0 } else { 1.0 });
        }
    }
}

impl State {
    pub(super) fn thumbnail(self: &Rc<Self>, index: usize, target: &ActionTarget) -> Retained<NSButton> {
        let this = Thumbnail::alloc(self.mtm).set_ivars(ThumbnailIvars { state: Rc::downgrade(self), index });
        // SAFETY: NSButton's designated initialiser, and the target is kept
        // alive in cell_targets for the lifetime of this grid.
        let button: Retained<Thumbnail> = unsafe { msg_send![super(this), initWithFrame: CGRect::ZERO] };
        unsafe {
            button.setTarget(Some(target));
            button.setAction(Some(ActionTarget::action()));
        }
        button.setButtonType(NSButtonType::MomentaryPushIn);
        button.setTitle(&NSString::new());
        button.setImagePosition(NSCellImagePosition::ImageOnly);
        Retained::into_super(button)
    }

    pub(super) fn focused_index(&self) -> Option<usize> {
        let responder = self.window.firstResponder()?;
        Some(responder.downcast_ref::<Thumbnail>()?.ivars().index)
    }

    fn focus_tile(&self, index: usize) {
        let button = self.tiles.borrow().get(index).map(|tile| tile.thumb.clone());
        if let Some(button) = button {
            self.window.makeFirstResponder(Some(&button));
        }
    }

    pub(super) fn restore_focus(&self, index: usize) {
        if self.tiles.borrow().is_empty() {
            self.window.makeFirstResponder(Some(&self.search_field));
        } else {
            self.focus_tile(index);
        }
    }

    fn shortcut(self: &Rc<Self>, event: &NSEvent) -> bool {
        let flags = event.modifierFlags();
        if event.r#type() != NSEventType::KeyDown
            || !flags.contains(Flags::Command)
            || flags.intersects(Flags::Control | Flags::Option)
        {
            return false;
        }
        let Some(letter) = event.charactersIgnoringModifiers() else { return false };
        let composing = self
            .window
            .firstResponder()
            .is_some_and(|r| r.downcast_ref::<NSTextView>().is_some_and(|text| text.hasMarkedText()));
        let focus = self.focused_index();
        let Some(cmd) =
            history_keys::command(&letter.to_string(), flags.contains(Flags::Shift), focus.is_some(), composing)
        else {
            return false;
        };
        if event.isARepeat() {
            return true;
        }
        match cmd {
            Command::Find => {
                // SAFETY: select the text of this window's live search field.
                unsafe { self.search_field.selectText(None) };
            }
            Command::Results => self.focus_tile(0),
            Command::SelectAll(selected) => self.select_all(selected),
            Command::Export => self.export_selection(),
            Command::CopyText => {
                let Some(index) = focus else { return false };
                if !self.search.borrow().get(index).is_some_and(|item| item.kind != ItemKind::Recording) {
                    return false;
                }
                self.item_action(index, HistoryAction::CopyText);
            }
            Command::Copy | Command::Reveal => {
                let Some(index) = focus else { return false };
                self.item_action(index, if cmd == Command::Copy { HistoryAction::Copy } else { HistoryAction::Reveal });
            }
        }
        true
    }

    fn item_action(&self, index: usize, action: fn(PathBuf) -> HistoryAction) {
        let path = self.search.borrow().get(index).map(|item| item.path.clone());
        if let Some(path) = path {
            self.emit(action(path));
        }
    }

    fn tile_key(self: &Rc<Self>, index: usize, event: &NSEvent) -> bool {
        let shown = self.tiles.borrow().len();
        let total = self.search.borrow().len();
        let columns = Grid::new(self.grid_content.get().width).columns;
        let Some(key) = history_keys::key(event.keyCode(), event.isARepeat(), index, columns, shown, total) else {
            return false;
        };
        match key {
            Key::Focus(next) if next >= shown => {
                // Keep the receiving NSButton alive while replacing its grid.
                let _sender = self.tiles.borrow()[index].thumb.clone();
                self.limit.set(self.limit.get().saturating_add(PAGE).max(next + 1));
                self.rebuild_at(Some(next));
            }
            Key::Focus(next) => self.focus_tile(next),
            Key::Open => self.item_action(index, HistoryAction::Reopen),
            Key::Toggle => {
                let checked = self.tiles.borrow()[index].check.state() == NSControlStateValueOn;
                self.toggle_selection(index, !checked);
            }
            Key::Consume => {}
        }
        true
    }
}
