//! Read-only search view. One image point per source pixel keeps OCR
//! coordinates independent of the display's backing scale.
use super::*;
use lumora_core::history::ocr_hits::Hits;
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn};

const WIDTH: f64 = 620.;
const HEIGHT: f64 = 330.;

fn counter(hits: &Hits) -> String {
    let (index, total) = hits.position();
    trf(Msg::HistoryHitCount, &[&index, &total])
}

/// Center the full occurrence if it fits. A union spanning distant runs
/// can have its midpoint in empty space, so anchor a wide hit at its start.
fn focus(hits: &Hits, image: Rect, viewport: Rect) -> (Vec<Rect>, Rect) {
    let hit = hits.current();
    let highlights = hit.fragments.iter().filter_map(|r| r.inset(-3., -3.).intersection(&image)).collect();
    let w = viewport.width().min(image.width());
    let h = viewport.height().min(image.height());
    let anchor = if hit.rect.width() > w || hit.rect.height() > h { hit.fragments[0] } else { hit.rect };
    let x = anchor.min_x() - (w - anchor.width()).max(0.) / 2.;
    let y = anchor.min_y() - (h - anchor.height()).max(0.) / 2.;
    let visible = Rect::new(x, y, w, h).translated_within(&image);
    (highlights, visible)
}

/// True requests the normal editor route (including a linked document).
pub fn show(mtm: MainThreadMarker, image: &CGImage, hits: Hits) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryHitTitle)));
    alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryHitHelp)));
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., WIDTH, HEIGHT + 40.)));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0., 40., WIDTH, HEIGHT)));
    scroll.setHasVerticalScroller(true);
    scroll.setHasHorizontalScroller(true);
    let (w, h) = lumora_capture::image::pixel_size(image);
    let bounds = Rect::new(0., 0., w as f64, h as f64);
    let canvas = FlippedView::new(mtm, cg_rect(bounds));
    let ns = NSImage::initWithCGImage_size(NSImage::alloc(), image, CGSize::new(w as f64, h as f64));
    let picture = NSImageView::imageViewWithImage(&ns, mtm);
    picture.setFrame(cg_rect(bounds));
    picture.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    canvas.addSubview(&picture);
    let markers = RefCell::new(Vec::<Retained<NSView>>::new());
    scroll.setDocumentView(Some(&canvas));
    form.addSubview(&scroll);
    alert.setAccessoryView(Some(&form));
    let count = super::image_controls::label(mtm, &form, Rect::new(0., 6., 240., 22.), &counter(&hits));
    let multiple = hits.ordered().len() > 1;
    let hits = RefCell::new(hits);
    let update = Rc::new(move |direction: Option<bool>| {
        let mut hits = hits.borrow_mut();
        if let Some(forward) = direction {
            hits.advance(forward);
        }
        let text = NSString::from_str(&counter(&hits));
        count.setStringValue(&text);
        count.setToolTip(Some(&text));
        count.setAccessibilityLabel(Some(&text));
        let size = scroll.contentSize();
        let (frames, visible) = focus(&hits, bounds, Rect::new(0., 0., size.width, size.height));
        let mut markers = markers.borrow_mut();
        while markers.len() < frames.len() {
            let marker = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::ZERO));
            marker.setWantsLayer(true);
            if let Some(layer) = marker.layer() {
                layer.setCornerRadius(3.);
                layer.setBorderWidth(2.);
                layer.setBorderColor(Some(&NSColor::systemOrangeColor().CGColor()));
                layer.setBackgroundColor(Some(&NSColor::systemYellowColor().colorWithAlphaComponent(0.32).CGColor()));
            }
            canvas.addSubview(&marker);
            markers.push(marker);
        }
        for (index, marker) in markers.iter().enumerate() {
            marker.setHidden(index >= frames.len());
            if let Some(frame) = frames.get(index) {
                marker.setFrame(cg_rect(*frame));
            }
        }
        canvas.scrollRectToVisible(cg_rect(visible));
    });
    let mut targets = Vec::new();
    for (forward, x, title) in [(false, 254., Msg::HistoryHitPrevious), (true, 440., Msg::HistoryHitNext)] {
        let refresh = update.clone();
        let target = ActionTarget::new(mtm, move |_| refresh(Some(forward)));
        // SAFETY: retain each target through the modal session.
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(tr(title)),
                Some(&target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        button.setFrame(cg_rect(Rect::new(x, 2., 180., 30.)));
        button.setEnabled(multiple);
        form.addSubview(&button);
        targets.push(target);
    }
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ResetPermissionClose)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryReopen)));
    update(None);
    alert.runModal() == NSAlertSecondButtonReturn
}
