//! Transparent hit surface with the same origin and bounds as the image.
use super::*;
use lumora_core::history::mask::drag_area;
use objc2_app_kit::{NSBezierPath, NSCursor, NSEvent};

pub(super) struct Drag {
    size: (usize, usize),
    field: Retained<NSTextField>,
    start: Cell<Option<CGPoint>>,
    current: Cell<Option<CGPoint>>,
    pending: RefCell<Vec<CGRect>>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LumoraMaskCanvas"]
    #[ivars = Drag]
    pub(super) struct Canvas;

    unsafe impl NSObjectProtocol for Canvas {}

    impl Canvas {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }

        #[unsafe(method(resetCursorRects))]
        fn cursor_rects(&self) {
            self.addCursorRect_cursor(self.bounds(), &NSCursor::crosshairCursor());
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if self.window().is_some_and(|w| w.makeFirstResponder(None)) {
                self.ivars().start.set(Some(self.convertPoint_fromView(event.locationInWindow(), None)));
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.ivars().current.set(Some(self.convertPoint_fromView(event.locationInWindow(), None)));
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let d = self.ivars();
            d.current.set(None);
            self.setNeedsDisplay(true);
            let Some(a) = d.start.take() else { return };
            let b = self.convertPoint_fromView(event.locationInWindow(), None);
            let size = self.bounds().size;
            let unit = |p: CGPoint| (p.x / size.width, p.y / size.height);
            if let Some(area) = drag_area(d.size, unit(a), unit(b)) {
                let mut text = d.field.stringValue().to_string();
                if !text.trim().is_empty() {
                    text.push_str("; ");
                }
                text.push_str(&area);
                d.field.setStringValue(&NSString::from_str(&text));
                d.pending.borrow_mut().push(rectangle(a, b));
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: CGRect) {
            let d = self.ivars();
            NSColor::blackColor().setFill();
            let paint = |r| NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, 0., 0.).fill();
            for rect in d.pending.borrow().iter() {
                paint(*rect);
            }
            if let (Some(a), Some(b)) = (d.start.get(), d.current.get()) {
                paint(rectangle(a,b));
            }
        }
    }
);

fn rectangle(a: CGPoint, b: CGPoint) -> CGRect {
    cg_rect(Rect::new(a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs()))
}

impl Canvas {
    /// Drag feedback can outlive a later edit to the coordinates field.
    /// Always replace it with a freshly rasterized preview before approval.
    pub(super) fn has_pending(&self) -> bool {
        !self.ivars().pending.borrow().is_empty()
    }

    pub(super) fn new(
        mtm: MainThreadMarker,
        frame: CGRect,
        size: (usize, usize),
        field: &Retained<NSTextField>,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Drag {
            size,
            field: field.clone(),
            start: Cell::new(None),
            current: Cell::new(None),
            pending: RefCell::default(),
        });
        // SAFETY: NSView's designated initializer on the main thread.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}
