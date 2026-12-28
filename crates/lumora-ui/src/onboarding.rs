//! Screen Recording guide. Only explicit button presses ask for access.
//! Recheck when this window regains focus, without an idle polling timer.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBezelStyle, NSButton, NSColor, NSFont, NSImageView, NSTextField, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
    NSWindowTitleVisibility,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSString};

use lumora_core::hotkey::Hotkey;
use lumora_core::i18n::{language, Msg};
use lumora_core::onboarding::{Presentation, Step};

use crate::events::{EventSink, OnboardingAction, UiEvent};
use crate::tokens::typography;
use crate::util::{cg_rect, weight, ActionTarget};
use lumora_core::geometry::Rect;

const W: f64 = 580.0;
const H: f64 = 456.0;

struct DelegateIvars {
    id: u64,
    sink: RefCell<Option<EventSink>>,
    lost_focus: Cell<bool>,
}

define_class!(
    /// Closing the window (red button, Esc, ⌘W) counts as "Not Now", so the
    /// app forgets the panel and shows a fresh one next time.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LumoraOnboardingWindowDelegate"]
    #[ivars = DelegateIvars]
    struct WindowDelegate;

    unsafe impl NSObjectProtocol for WindowDelegate {}

    unsafe impl NSWindowDelegate for WindowDelegate {
        #[unsafe(method(windowDidResignKey:))]
        fn resigned(&self, _notification: &NSNotification) {
            self.ivars().lost_focus.set(true);
        }

        #[unsafe(method(windowDidBecomeKey:))]
        fn focused(&self, _notification: &NSNotification) {
            let ivars = self.ivars();
            if ivars.lost_focus.replace(false) {
                if let Some(sink) = ivars.sink.borrow().clone() {
                    sink(UiEvent::Onboarding(ivars.id, OnboardingAction::Returned));
                }
            }
        }

        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            let sink = self.ivars().sink.borrow().clone();
            if let Some(sink) = sink {
                sink(UiEvent::Onboarding(self.ivars().id, OnboardingAction::Dismiss));
            }
        }
    }
);

impl WindowDelegate {
    fn new(mtm: MainThreadMarker, id: u64, sink: EventSink) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars {
            id,
            sink: RefCell::new(Some(sink)),
            lost_focus: Cell::new(false),
        });
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }
}

/// The onboarding window.
pub struct Onboarding {
    window: Retained<NSWindow>,
    delegate: Retained<WindowDelegate>,
    id: u64,
    rendered: Cell<Option<Presentation>>,
    menu: Retained<NSTextField>,
    labels: Vec<(Msg, Retained<NSTextField>)>,
    heading: Retained<NSTextField>,
    body: Retained<NSTextField>,
    hint: Retained<NSTextField>,
    request: Retained<NSButton>,
    check: Retained<NSButton>,
    settings: Retained<NSButton>,
    relaunch: Retained<NSButton>,
    dismiss: Retained<NSButton>,
    _targets: Vec<Retained<ActionTarget>>,
}

impl std::fmt::Debug for Onboarding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Onboarding").field("step", &self.step()).finish()
    }
}

impl Onboarding {
    pub fn show(mtm: MainThreadMarker, sink: EventSink, id: u64, step: Step, shortcut: Option<Hotkey>) -> Self {
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::FullSizeContentView;
        let frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(W, H));
        // Esc closes it like ⌘W.
        let window = crate::esc_window::create(mtm, frame, style);
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitlebarAppearsTransparent(true);
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setMovableByWindowBackground(true);

        let bg = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame);
        bg.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
        bg.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        bg.setState(NSVisualEffectState::FollowsWindowActiveState);

        let mark = NSImageView::imageViewWithImage(&crate::icon::app_mark(64.0), mtm);
        mark.setFrame(cg_rect(Rect::new(24.0, H - 96.0, 64.0, 64.0)));
        bg.addSubview(&mark);

        // Frames are in points from the top, in reading order. Reserve room
        // for wrapped text so changing language doesn't resize the panel.
        let label = |x: f64, top: f64, height: f64, size: f64, weight: f64| {
            let field = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
            field.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
            field.setFrame(cg_rect(Rect::new(x, H - top - height, W - x - 26.0, height)));
            bg.addSubview(&field);
            field
        };
        let title = label(100.0, 28.0, 30.0, typography::TITLE, weight::BOLD);
        let menu = label(100.0, 60.0, 40.0, typography::BODY, weight::REGULAR);
        menu.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let heading = label(28.0, 115.0, 23.0, 16.0, weight::SEMIBOLD);
        let body = label(28.0, 143.0, 56.0, typography::BODY, weight::REGULAR);
        let hint = label(28.0, 200.0, 38.0, typography::BODY, weight::REGULAR);
        hint.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let optional = label(28.0, 249.0, 23.0, 16.0, weight::SEMIBOLD);
        let mut labels = vec![(Msg::WelcomeTitle, title), (Msg::OnboardingOptional, optional)];
        for (index, key) in [Msg::OnboardingMic, Msg::OnboardingSpeech, Msg::OnboardingInput, Msg::OnboardingKeychain]
            .into_iter()
            .enumerate()
        {
            labels.push((key, label(28.0, 278.0 + index as f64 * 25.0, 23.0, typography::BODY, weight::REGULAR)));
        }

        let mut targets = Vec::new();
        let mut button = |x: f64, width: f64, action: OnboardingAction| {
            let sink = sink.clone();
            let t = ActionTarget::new(mtm, move |_| sink(UiEvent::Onboarding(id, action)));
            // SAFETY: the guide retains all its targets until it closes.
            let b = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(""),
                    Some(&t),
                    Some(ActionTarget::action()),
                    mtm,
                )
            };
            b.setBezelStyle(NSBezelStyle::Push);
            b.setFrame(cg_rect(Rect::new(x, 23.0, width, 32.0)));
            bg.addSubview(&b);
            targets.push(t);
            b
        };
        let settings = button(20.0, 188.0, OnboardingAction::OpenSystemSettings);
        let relaunch = button(210.0, 102.0, OnboardingAction::Relaunch);
        let dismiss = button(314.0, 102.0, OnboardingAction::Dismiss);
        let request = button(418.0, 142.0, OnboardingAction::RequestAccess);
        let check = button(418.0, 142.0, OnboardingAction::CheckAgain);

        window.setContentView(Some(&bg));
        let delegate = WindowDelegate::new(mtm, id, sink);
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        window.center();
        window.setLevel(objc2_app_kit::NSFloatingWindowLevel);
        let guide = Self {
            window,
            delegate,
            id,
            rendered: Cell::new(None),
            menu,
            labels,
            heading,
            body,
            hint,
            request,
            check,
            settings,
            relaunch,
            dismiss,
            _targets: targets,
        };
        guide.update(step, shortcut);
        guide.bring_to_front(mtm);
        guide
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn step(&self) -> Step {
        self.rendered.get().expect("guide has been presented").step
    }

    pub fn update(&self, step: Step, shortcut: Option<Hotkey>) {
        let next = Presentation::new(step, language(), shortcut);
        let previous = self.rendered.replace(Some(next));
        if previous == Some(next) {
            return;
        }
        let changes = next.changes_from(previous);
        let localized = |key: Msg| NSString::from_str(key.text(next.language()));
        if changes.fixed_text {
            self.menu.setStringValue(&NSString::from_str(next.menu_hint_text()));
            self.window.setTitle(&localized(Msg::WelcomeTitle));
            for (key, field) in &self.labels {
                field.setStringValue(&localized(*key));
            }
            self.request.setTitle(&localized(Msg::GrantAccess));
            self.settings.setTitle(&localized(Msg::OpenSystemSettings));
            self.relaunch.setTitle(&localized(Msg::Relaunch));
            self.check.setTitle(&localized(Msg::OnboardingCheck));
        }
        if changes.status_text {
            let (heading, body) = step.labels();
            self.heading.setStringValue(&localized(heading));
            self.body.setStringValue(&localized(body));
        }
        if changes.action_hint {
            self.hint.setStringValue(&NSString::from_str(&next.action_hint_text()));
        }
        let allowed = step.allowed();
        if changes.dismiss_title {
            self.dismiss.setTitle(&localized(if allowed { Msg::OnboardingFinish } else { Msg::NotNow }));
        }
        if !changes.controls {
            return;
        }
        let intro = step == Step::Intro;
        self.request.setHidden(!intro);
        self.check.setHidden(intro || allowed);
        self.relaunch.setHidden(!matches!(step, Step::Settings | Step::Granted));
        self.dismiss.setFrame(cg_rect(if allowed {
            Rect::new(418.0, 23.0, 142.0, 32.0)
        } else {
            Rect::new(314.0, 23.0, 102.0, 32.0)
        }));
        // Return never relaunches the app. Hidden controls lose their key equivalent.
        for (button, active) in [(&self.request, intro), (&self.check, !intro && !allowed), (&self.dismiss, allowed)] {
            button.setKeyEquivalent(&NSString::from_str(if active { "\r" } else { "" }));
        }
        self.window.recalculateKeyViewLoop();
    }

    /// Show the window again (it may have been closed with its close button
    /// or Esc, or be hidden behind other windows).
    pub fn bring_to_front(&self, mtm: MainThreadMarker) {
        if !self.window.isVisible() {
            self.window.center();
        }
        crate::util::force_activate(mtm);
        self.window.makeKeyAndOrderFront(None);
        self.window.orderFrontRegardless();
    }

    /// One log line about the window: `visible=… key=… occluded=… level=…
    /// frame=… screen=… app_active=…`, for "the window never shows" reports.
    pub fn diagnostics(&self, mtm: MainThreadMarker) -> String {
        let w = &self.window;
        let f = w.frame();
        let visible_now = w.occlusionState().contains(objc2_app_kit::NSWindowOcclusionState::Visible);
        format!(
            "visible={} key={} on_screen_unoccluded={} level={} frame=({:.0},{:.0} {:.0}x{:.0}) screen={} app_active={}",
            w.isVisible(),
            w.isKeyWindow(),
            visible_now,
            w.level(),
            f.origin.x,
            f.origin.y,
            f.size.width,
            f.size.height,
            w.screen().is_some(),
            objc2_app_kit::NSApplication::sharedApplication(mtm).isActive(),
        )
    }

    /// Whether the window is on screen.
    pub fn is_visible(&self) -> bool {
        self.window.isVisible()
    }

    pub fn close(&self) {
        self.window.orderOut(None);
    }
}

impl Drop for Onboarding {
    fn drop(&mut self) {
        self.delegate.ivars().sink.borrow_mut().take();
        self.window.setDelegate(None);
        self.window.orderOut(None);
    }
}
