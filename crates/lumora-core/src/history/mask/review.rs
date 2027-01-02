//! An edit references the immutable OCR proposals by index. Only validated
//! source-pixel rectangles enter the preview and the PNG writer.
use super::{Error, Photo, Preview, Region};

const MAX_MANUAL: usize = 64;

#[derive(Clone, PartialEq, Eq)]
pub struct Edit {
    pub enabled: Vec<bool>,
    pub manual: String,
}

impl Preview {
    pub fn edits(&self) -> Vec<Edit> {
        self.photos.iter().map(|p| Edit { enabled: vec![true; p.regions.len()], manual: String::new() }).collect()
    }

    /// Validate the complete batch first. Invalid input must never replace a
    /// portion of the last review or be silently dropped on confirmation.
    pub fn update(&mut self, edits: &[Edit]) -> Result<(), usize> {
        if edits.len() != self.photos.len() {
            return Err(edits.len().min(self.photos.len()));
        }
        let mut masks = Vec::with_capacity(edits.len());
        for (i, (photo, edit)) in self.photos.iter().zip(edits).enumerate() {
            if photo.regions.len() != edit.enabled.len() {
                return Err(i);
            }
            let mut active: Vec<_> = photo
                .regions
                .iter()
                .zip(&edit.enabled)
                .filter(|(_, yes)| **yes)
                .map(|(region, _)| region.clone())
                .collect();
            active.extend(manual_areas(&edit.manual, photo.size()).map_err(|_| i)?);
            masks.push(active);
        }
        for (photo, active) in self.photos.iter_mut().zip(masks) {
            photo.active = active;
        }
        Ok(())
    }
}

impl Photo {
    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    pub fn active_count(&self) -> usize {
        self.active.len()
    }
}

fn manual_areas(value: &str, (w, h): (usize, usize)) -> Result<Vec<Region>, Error> {
    let mut areas = Vec::new();
    if value.trim().is_empty() {
        return Ok(areas);
    }
    for entry in value.split([';', '；']) {
        if areas.len() == MAX_MANUAL {
            return Err(Error::Rules);
        }
        let mut parts = entry.split([',', '，']);
        let mut number = || parts.next().and_then(|s| s.trim().parse::<usize>().ok()).ok_or(Error::Rules);
        let left = number()?;
        let top = number()?;
        let right = left.checked_add(number()?).ok_or(Error::Rules)?;
        let bottom = top.checked_add(number()?).ok_or(Error::Rules)?;
        if parts.next().is_some() || left >= right || top >= bottom || right > w || bottom > h {
            return Err(Error::Rules);
        }
        areas.push(Region { left, top, right, bottom, labels: Vec::new() });
    }
    Ok(areas)
}

/// Top-left normalized drag, in either direction. Round outwards so masks
/// include partially covered pixels. A click alone never creates a mask.
pub fn drag_area((w, h): (usize, usize), start: (f64, f64), end: (f64, f64)) -> Option<String> {
    let axis = |a: f64, b: f64, limit: usize| {
        if !a.is_finite() || !b.is_finite() {
            return None;
        }
        let a = a.clamp(0., 1.) * limit as f64;
        let b = b.clamp(0., 1.) * limit as f64;
        let left = a.min(b).floor() as usize;
        (a != b).then(|| (left, a.max(b).ceil() as usize - left))
    };
    let (x, width) = axis(start.0, end.0, w)?;
    let (y, height) = axis(start.1, end.1, h)?;
    Some(format!("{x},{y},{width},{height}"))
}

pub(super) fn fill(pixels: &mut [u8], (w, h): (usize, usize), (width, height): (usize, usize), areas: &[Region]) {
    for r in areas {
        let left = r.left * w / width;
        let right = (r.right * w).div_ceil(width);
        for y in r.top * h / height..(r.bottom * h).div_ceil(height) {
            for px in pixels[(y * w + left) * 4..(y * w + right) * 4].chunks_exact_mut(4) {
                px.copy_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reversed_drag_clips_outwards_and_matches_typed_edges() {
        let drag = drag_area((100, 50), (1.1, 0.75), (0.125, -0.1)).unwrap();
        assert_eq!(drag, "12,0,88,38");
        assert_eq!(
            manual_areas(&drag, (100, 50)).unwrap(),
            [Region { left: 12, top: 0, right: 100, bottom: 38, labels: vec![] }]
        );
        assert_eq!(manual_areas("0，0，1，1； 99,49,1,1", (100, 50)).unwrap().len(), 2);
        assert!(drag_area((100, 50), (0.01, 0.), (0.01, 1.)).is_none());
        assert!(drag_area((100, 50), (f64::NAN, 0.), (0., 1.)).is_none());
    }

    #[test]
    fn malformed_empty_overflowing_and_excess_areas_are_rejected() {
        for value in [
            "0,0,1",
            "0,0,1,2,3",
            "-1,0,1,1",
            "0,1,0,2",
            "0,0,1,1;",
            "1,0,8,1",
            "0,1,1,8",
            "1,1,18446744073709551615,2",
        ] {
            assert!(manual_areas(value, (8, 8)).is_err(), "{value}");
        }
        let edits = vec!["0,0,1,1"; MAX_MANUAL];
        assert!(manual_areas(&edits.join(";"), (8, 8)).is_ok());
        assert!(manual_areas(&format!("{};0,0,1,1", edits.join(";")), (8, 8)).is_err());
    }

    #[test]
    fn tiny_edge_mask_survives_downsampling_and_opaque_fill_preserves_neighbors() {
        let regions = manual_areas("999,499,1,1", (1000, 500)).unwrap();
        let mut pixels = [1, 2, 3, 4].repeat(8);
        fill(&mut pixels, (4, 2), (1000, 500), &regions);
        assert_eq!(pixels[..28], [1, 2, 3, 4].repeat(7));
        assert_eq!(pixels[28..], [0, 0, 0, 255]);
    }
}
