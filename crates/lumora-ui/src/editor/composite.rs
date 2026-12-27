//! Geometry shared by the bitmap compositor and its platform-independent tests.

use lumora_core::annotate::Document;
use lumora_core::Rect;

pub(super) struct ExportClip {
    canvas: Rect,
    crop: Option<Rect>,
}

impl ExportClip {
    pub fn new(doc: &Document, scale: f64) -> Self {
        // The bitmap rounds to whole pixels. Keep one pixel around the crop
        // so rounding and antialiasing cannot expose a fractional edge.
        let crop = doc.crop().map(|r| r.inset(-1.0 / scale, -1.0 / scale));
        Self { canvas: doc.canvas(), crop }
    }

    /// Redactions have no shadow. Skip only fully clipped draws. Intersecting
    /// the destination with the crop would stretch the filtered pixels and
    /// change the grid alignment of an overlapping redaction.
    pub fn redaction(&self, rect: Rect) -> Option<Rect> {
        let dest = rect.intersection(&self.canvas)?;
        if let Some(crop) = self.crop {
            crop.intersection(&dest)?;
        }
        Some(dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumora_core::Size;

    #[test]
    fn redactions_keep_the_canvas_destination_across_crop_edges() {
        let mut doc = Document::new(Size::new(100.0, 80.0));
        let partial = Rect::new(-4.0, 26.0, 35.0, 15.0);
        let outside = Rect::new(70.0, 10.0, 4.0, 10.0);
        let full = ExportClip::new(&doc, 2.0);
        assert_eq!(full.redaction(outside), Some(outside));
        assert_eq!(full.redaction(Rect::new(101.0, 0.0, 1.0, 8.0)), None);
        doc.set_crop(Some(Rect::new(20.0, 20.0, 30.25, 30.25)));
        for scale in [1.0, 1.5, 2.0, 3.0] {
            let clip = ExportClip::new(&doc, scale);
            assert_eq!(clip.redaction(partial), Some(Rect::new(0.0, 26.0, 31.0, 15.0)));
            assert_eq!(clip.redaction(outside), None);
            // A quarter pixel beyond the nominal edge may still be visible.
            let near = 50.25 + 0.25 / scale;
            for r in [Rect::new(near, 30.0, 8.0, 2.0), Rect::new(30.0, near, 2.0, 8.0)] {
                assert_eq!(clip.redaction(r), Some(r));
            }
            assert_eq!(clip.redaction(Rect::new(50.25 + 1.5 / scale, 30.0, 8.0, 2.0)), None);
        }
    }
}
