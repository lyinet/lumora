//! Audit reads a snapshot without holding the shared lock during file I/O.
//! As with auto-tag undo, publish the new snapshot and undo state only after
//! the checked index write succeeds on the preference queue.
use super::{on_main, preference_queue, user_initiated, App, HistoryState, Notice};
use lumora_core::history::audit::{Error, Queue, Receipt, Report};
use lumora_core::i18n::Msg;
use lumora_ui::history_window::audit::{self, Decision};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::Arc;

enum Job {
    Apply(Queue, String),
    Undo(Arc<Receipt>),
}

fn busy(h: &HistoryState) -> bool {
    h.pending_preferences != 0 || h.refresh_running || h.cleanup_running || h.integrity_running
}

fn reason(error: Error) -> Msg {
    match error {
        Error::Write => Msg::AuditWrite,
        Error::Conflict => Msg::AuditConflict,
        Error::InvalidTag => Msg::InboxTagHelp,
    }
}

impl App {
    pub(super) fn history_audit(self: &Rc<Self>, undo: bool) {
        let (generation, shared, last) = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() {
                return;
            }
            if h.reviewing_audit || busy(&h) {
                drop(h);
                return self.notify(Notice::Warning(Msg::HistoryBatchPending), None);
            }
            h.reviewing_audit = true;
            (h.generation.load(Ordering::SeqCst), h.index.clone(), h.audit_undo.last().cloned())
        };
        if undo {
            match last {
                Some(receipt) if audit::confirm_undo(self.mtm, &receipt) => {
                    self.write_audit(generation, Job::Undo(receipt));
                }
                Some(_) => self.end_audit(None),
                None => self.end_audit(Some(Msg::AuditUndoNone)),
            }
            return;
        }
        user_initiated().exec_async(move || {
            let rows = shared.lock().unwrap_or_else(|e| e.into_inner()).index.as_ref().map(|idx| idx.items.clone());
            let report = rows.map(|items| Report::scan(&items));
            on_main(move |app| {
                if !app.audit_current(generation) {
                    return app.end_audit(None);
                }
                let Some(report) = report else { return app.end_audit(Some(Msg::AuditConflict)) };
                match audit::review(app.mtm, report) {
                    Some(queue) => app.advance_audit(generation, queue, None),
                    None => app.end_audit(None),
                }
            });
        });
    }

    fn audit_current(&self, generation: u64) -> bool {
        let h = self.history.borrow();
        h.window.is_some() && h.generation.load(Ordering::SeqCst) == generation
    }

    fn end_audit(&self, warning: Option<Msg>) {
        self.history.borrow_mut().reviewing_audit = false;
        if let Some(msg) = warning {
            self.notify(Notice::Warning(msg), None);
        }
    }

    fn advance_audit(self: &Rc<Self>, generation: u64, mut queue: Queue, mut error: Option<Msg>) {
        while self.audit_current(generation) {
            if queue.remaining() == 0 {
                self.end_audit(None);
                return self.notify(Notice::Success(Msg::AuditDone), Some(audit::progress(&queue)));
            }
            match audit::step(self.mtm, &queue, error.take()) {
                Decision::Apply(tag) => return self.write_audit(generation, Job::Apply(queue, tag)),
                Decision::Skip => queue.skip(),
                Decision::Stop => {
                    self.end_audit(None);
                    if self.audit_current(generation) {
                        self.notify(Notice::Warning(Msg::AuditStopped), Some(audit::progress(&queue)));
                    }
                    return;
                }
            }
        }
        self.end_audit(None);
    }

    fn write_audit(self: &Rc<Self>, generation: u64, mut job: Job) {
        if !self.audit_current(generation) {
            return self.end_audit(None);
        }
        let (shared, live) = {
            let mut h = self.history.borrow_mut();
            if busy(&h) {
                drop(h);
                return self.end_audit(Some(Msg::HistoryBatchPending));
            }
            h.pending_preferences += 1;
            (h.index.clone(), h.generation.clone())
        };
        let path = self.history_index_path();
        preference_queue().exec_async(move || {
            let result = {
                let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
                let saved = state.index.as_mut()
                    .filter(|_| live.load(Ordering::SeqCst) == generation)
                    .ok_or(Error::Conflict)
                    .and_then(|index| {
                        let receipt = match &mut job {
                            Job::Apply(queue, tag) => Some(queue.apply_next(index, &path, tag)?),
                            Job::Undo(receipt) => {
                                receipt.undo(index, &path)?;
                                None
                            }
                        };
                        Ok((receipt, index.items.clone()))
                    });
                saved.map(|(receipt, items)| {
                    state.revision += 1;
                    (receipt, (items, state.revision))
                })
            };
            on_main(move |app| {
                app.history.borrow_mut().pending_preferences -= 1;
                let error = match result {
                    Ok((receipt, snapshot)) => {
                        if let Some(receipt) = receipt {
                            app.history.borrow_mut().audit_undo.push(Arc::new(receipt));
                        } else {
                            app.history.borrow_mut().audit_undo.pop();
                        }
                        app.history_loaded(snapshot);
                        None
                    }
                    Err(error) => Some(reason(error)),
                };
                if !app.audit_current(generation) {
                    return app.end_audit(None);
                }
                match job {
                    Job::Apply(queue, _) => app.advance_audit(generation, queue, error),
                    Job::Undo(_) => {
                        app.end_audit(error);
                        if error.is_none() {
                            app.notify(Notice::Success(Msg::AuditUndone), None);
                        }
                    }
                }
            });
        });
    }
}
