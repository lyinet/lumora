//! Layer management addresses stable annotation IDs, never row positions.
//! Changing metadata, moving one item and deleting a group are each one
//! normal document edit, so undo, redo and version replay share the same path.
use super::{AnnotationId, Arrangement, Editor, Effect};
use crate::annotate::{Command, LayerState};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerAction {
    Visible(AnnotationId, bool),
    Locked(AnnotationId, bool),
    Rename(AnnotationId, String),
    Raise(AnnotationId),
    Lower(AnnotationId),
    Delete(Vec<AnnotationId>),
    Arrange(Arrangement, Vec<AnnotationId>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerError {
    Busy,
    Missing,
    Locked,
    InvalidName,
    Hidden,
    TooFew,
}

impl Editor {
    pub fn edit_layer(&mut self, action: LayerAction) -> Result<Effect, LayerError> {
        use LayerAction::*;
        if self.is_interacting() || self.pending_crop().is_some() {
            return Err(LayerError::Busy);
        }
        let changed = match action {
            Arrange(op, ids) => self.arrange(op, ids)?,
            Delete(ids) => {
                // Validate the entire selection before deleting anything.
                // Top first keeps every remaining index valid in both directions.
                let mut requested: HashSet<_> = ids.into_iter().collect();
                let mut commands = Vec::with_capacity(requested.len());
                for (index, item) in self.doc.items().iter().enumerate().rev() {
                    if requested.remove(&item.id) {
                        if item.layer.locked {
                            return Err(LayerError::Locked);
                        }
                        commands.push(Command::Delete { index, item: item.clone() });
                    }
                }
                if !requested.is_empty() {
                    return Err(LayerError::Missing);
                }
                self.doc.execute(Command::Batch(commands))
            }
            Visible(id, visible) => {
                let index = self.doc.index_of(id).ok_or(LayerError::Missing)?;
                self.doc.update_at(index, |a| a.layer.hidden = !visible)
            }
            Locked(id, locked) => {
                let index = self.doc.index_of(id).ok_or(LayerError::Missing)?;
                self.doc.update_at(index, |a| a.layer.locked = locked)
            }
            Rename(id, name) => {
                let item = self.doc.get(id).ok_or(LayerError::Missing)?;
                if item.layer.locked {
                    return Err(LayerError::Locked);
                }
                let name = name.trim();
                if !LayerState::valid_name(name) {
                    return Err(LayerError::InvalidName);
                }
                self.doc.update(id, |a| a.layer.name = name.to_owned())
            }
            Raise(id) | Lower(id) => {
                let from = self.doc.index_of(id).ok_or(LayerError::Missing)?;
                if self.doc.items()[from].layer.locked {
                    return Err(LayerError::Locked);
                }
                let to = if matches!(action, Raise(_)) {
                    (from + 1).min(self.doc.items().len() - 1)
                } else {
                    from.saturating_sub(1)
                };
                self.doc.execute(Command::Reorder { id, from, to })
            }
        };
        if !changed {
            return Ok(Effect::None);
        }
        if self.selected.is_some_and(|id| self.doc.get(id).is_none_or(|a| !a.layer.editable())) {
            self.selected = None;
        }
        Ok(Effect::Redraw)
    }
}

#[cfg(test)]
mod tests;
