//! Arrange checked layers in uncropped document coordinates. Grid preferences
//! are per editor and never change the document by themselves.
use super::{Annotation, AnnotationId, Editor, LayerError, Point, Shape};
use crate::annotate::Command;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrangement {
    Left,
    CenterX,
    Right,
    Top,
    CenterY,
    Bottom,
    SpaceX,
    SpaceY,
    Snap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub enabled: bool,
    spacing: u16,
}

impl Default for Grid {
    fn default() -> Self {
        Self { enabled: false, spacing: 8 }
    }
}

impl Grid {
    pub const MAX: u16 = 512;

    pub fn spacing(self) -> u16 {
        self.spacing
    }

    fn nearest(self, p: Point) -> Point {
        let step = f64::from(self.spacing);
        Point::new((p.x / step).round() * step, (p.y / step).round() * step)
    }

    pub(super) fn snap(self, p: Point) -> Point {
        if self.enabled {
            self.nearest(p)
        } else {
            p
        }
    }
}

// Badges and text are positioned by their insertion points.
pub(super) fn anchor(a: &Annotation) -> Point {
    match a.shape {
        Shape::Step { center } => center,
        Shape::Text { origin, .. } => origin,
        _ => a.shape.bounds(&a.style).origin,
    }
}

fn translate(commands: &mut Vec<Command>, item: &Annotation, delta: Point) {
    if delta.x.abs() < 1e-9 && delta.y.abs() < 1e-9 {
        return;
    }
    let shape = item.shape.translated(delta.x, delta.y);
    let after = Annotation { shape, layer: item.layer.clone(), ..*item };
    commands.push(Command::Replace { before: item.clone(), after });
}

impl Editor {
    pub fn grid(&self) -> Grid {
        self.grid
    }

    pub fn set_grid(&mut self, enabled: bool, spacing: u16) -> bool {
        if !(1..=Grid::MAX).contains(&spacing) || self.is_interacting() {
            return false;
        }
        self.grid = Grid { enabled, spacing };
        true
    }

    pub(super) fn arrange(&mut self, op: Arrangement, ids: Vec<AnnotationId>) -> Result<bool, LayerError> {
        use Arrangement::*;
        let mut ids: HashSet<_> = ids.into_iter().collect();
        if ids.is_empty() {
            return Err(LayerError::TooFew);
        }
        let vertical = matches!(op, Top | CenterY | Bottom | SpaceY);
        let distribute = matches!(op, SpaceX | SpaceY);
        let mut spans = Vec::with_capacity(ids.len());
        let mut commands = Vec::new();
        for item in self.doc.items() {
            if !ids.remove(&item.id) {
                continue;
            }
            if item.layer.locked {
                return Err(LayerError::Locked);
            }
            if item.layer.hidden {
                return Err(LayerError::Hidden);
            }
            if op == Snap {
                let p = anchor(item);
                translate(&mut commands, item, self.grid.nearest(p) - p);
            } else {
                // Rect::union discards zero-width/height lines.
                let r = item.shape.bounds(&item.style);
                let (start, length) = if vertical { (r.min_y(), r.height()) } else { (r.min_x(), r.width()) };
                spans.push((item, start, length));
            }
        }
        if !ids.is_empty() {
            return Err(LayerError::Missing);
        }
        if op == Snap {
            return Ok(self.doc.execute(Command::Batch(commands)));
        }
        let n = spans.len();
        if n < if distribute { 3 } else { 2 } {
            return Err(LayerError::TooFew);
        }
        let mut shift = |item, d| {
            translate(&mut commands, item, if vertical { Point::new(0., d) } else { Point::new(d, 0.) });
        };
        if distribute {
            // Stable ties follow paint order, regardless of check order.
            spans.sort_by(|a, b| a.1.total_cmp(&b.1));
            let mut cursor = spans[0].1 + spans[0].2;
            let middle = &spans[1..n - 1];
            let gap = (spans[n - 1].1 - cursor - middle.iter().map(|s| s.2).sum::<f64>()) / (n - 1) as f64;
            for &(item, start, length) in middle {
                shift(item, cursor + gap - start);
                cursor += length + gap;
            }
        } else {
            let lo = spans.iter().map(|s| s.1).fold(f64::INFINITY, f64::min);
            let hi = spans.iter().map(|s| s.1 + s.2).fold(f64::NEG_INFINITY, f64::max);
            for (item, start, length) in spans {
                let target = match op {
                    Left | Top => lo,
                    Right | Bottom => hi - length,
                    CenterX | CenterY => (lo + hi - length) / 2.,
                    _ => unreachable!(),
                };
                shift(item, target - start);
            }
        }
        Ok(self.doc.execute(Command::Batch(commands)))
    }
}

#[cfg(test)]
mod tests;
