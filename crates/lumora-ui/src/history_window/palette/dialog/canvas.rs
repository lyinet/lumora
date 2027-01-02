use super::*;
use objc2_app_kit::{NSControlTextEditingDelegate, NSCursor, NSEvent, NSTextFieldDelegate};

// Transparent hit surface covering exactly the fitted image, excluding
// padding. The image view behind it displays the same top-left origin.
define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LumoraPaletteCanvas"]
    #[ivars = Weak<Controls>]
    pub(super) struct Canvas;

    unsafe impl NSObjectProtocol for Canvas {}
    unsafe impl NSControlTextEditingDelegate for Canvas {
        #[unsafe(method(controlTextDidChange:))]
        fn changed(&self, _note: &NSNotification) {
            if let Some(controls) = self.ivars().upgrade() {
                controls.check();
            }
        }
    }
    unsafe impl NSTextFieldDelegate for Canvas {}

    impl Canvas {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool { true }

        #[unsafe(method(resetCursorRects))]
        fn cursor_rects(&self) {
            self.addCursorRect_cursor(self.bounds(), &NSCursor::crosshairCursor());
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if let Some(window)=self.window() {
                window.makeFirstResponder(Some(self));
            }
            self.pick(event);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.pick(event);
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            let (dx,dy)=match event.keyCode() {
                123=>(-1,0),
                124=>(1,0),
                125=>(0,1),
                126=>(0,-1),
                _=>{
                    let _:()=unsafe {msg_send![super(self), keyDown: event]};
                    return;
                }
            };
            if let Some(c)=self.ivars().upgrade() {
                c.panel.borrow_mut().step(dx,dy);
                c.refresh_sample();
            }
        }
    }
);

impl Canvas {
    pub(super) fn new(mtm: MainThreadMarker, frame: CGRect, c: &Rc<Controls>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Rc::downgrade(c));
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn pick(&self, event: &NSEvent) {
        if let Some(c) = self.ivars().upgrade() {
            let p = self.convertPoint_fromView(event.locationInWindow(), None);
            let size = self.bounds().size;
            c.panel.borrow_mut().pick(p.x / size.width, p.y / size.height);
            c.refresh_sample();
        }
    }
}
