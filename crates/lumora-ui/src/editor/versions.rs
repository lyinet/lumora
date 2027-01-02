//! Saved version picker and comparison. No live editor borrow crosses a
//! modal loop. Restore the exact document shown in the comparison.
use super::{EditorWindow, State};
use lumora_core::annotate::Effect;
use lumora_core::format::format_utc;
use lumora_core::i18n::{tr, trf, Msg};
use lumora_core::lumora_doc::versions::{AnnotationVersion, Versions};
use std::rc::Rc;
use std::sync::Arc;

mod dialog;

enum Choice {
    Back,
    Cancel,
    Restore,
}

fn label(version: &AnnotationVersion) -> String {
    let when = version.saved_at.map(format_utc).unwrap_or_else(|| tr(Msg::VersionsLegacy).to_owned());
    let mut row = trf(Msg::VersionsRow, &[&version.number, &when, &version.layers(), &version.strokes()]);
    let (hidden, locked) = (version.hidden_layers(), version.locked_layers());
    if hidden != 0 || locked != 0 {
        row.push_str(" · ");
        row.push_str(&trf(Msg::LayersVersion, &[&hidden, &locked]));
    }
    if version.cropped() {
        row.push_str(" · ");
        row.push_str(tr(Msg::VersionsCropped));
    }
    row
}

pub struct VersionReview {
    state: Rc<State>,
    revision: u64,
}

impl EditorWindow {
    /// The app can drop its window-map borrow before showing either dialog.
    pub fn version_review(&self, origin: &Arc<()>, revision: u64) -> Option<VersionReview> {
        (!self.state.closed.get() && Arc::ptr_eq(&self.state.window_session, origin))
            .then(|| VersionReview { state: self.state.clone(), revision })
    }
}

impl VersionReview {
    fn check_current(&self) -> Result<(), Msg> {
        let state = &self.state;
        let editor = state.editor.borrow();
        if state.closed.get()
            || state.text.borrow().is_some()
            || state.redact_job.borrow().is_some()
            || state.ai_request.get() != 0
            || editor.is_interacting()
            || editor.pending_crop().is_some()
            || editor.document().revision() != self.revision
        {
            return Err(Msg::VersionsBusy);
        }
        Ok(())
    }

    pub fn show(self, versions: Versions) -> Result<bool, Msg> {
        let rows: Vec<_> = versions.entries().iter().map(label).collect();
        let mut selected = 0;
        loop {
            self.check_current()?;
            let Some(index) = dialog::pick(&self.state, &rows, selected) else { return Ok(false) };
            self.check_current()?;
            let saved = versions.document(index).map_err(|_| Msg::VersionsFailed)?;
            let matches = {
                let editor = self.state.editor.borrow();
                let doc = editor.document();
                if doc.size() != saved.size() {
                    return Err(Msg::VersionsFailed);
                }
                doc.items() == saved.items() && doc.crop() == saved.crop()
            };
            match dialog::compare(&self.state, &rows[index], &saved, matches)? {
                Choice::Cancel => return Ok(false),
                Choice::Back => selected = index,
                Choice::Restore => {
                    self.check_current()?;
                    if matches {
                        return Ok(false);
                    }
                    if self.state.editor.borrow_mut().restore_version(&saved) != Effect::Redraw {
                        return Err(Msg::VersionsFailed);
                    }
                    self.state.sync(None);
                    return Ok(true);
                }
            }
        }
    }
}
