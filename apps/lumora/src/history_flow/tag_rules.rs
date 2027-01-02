//! Run rules over the shared history, then decode only the page under review.
use super::{
    make_thumbnail, on_main, preference_queue, user_initiated, App, HistoryState, ItemKind, Notice, ThumbRequest,
    Thumbnailer,
};
use lumora_core::history::tag_rules::{Batch, Error, Plan, Rules, RULES_FILE};
use lumora_core::i18n::Msg;
use lumora_ui::history_window::tag_rules::{self, Choice};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::Arc;

enum Review {
    Start(Rules),
    Page(Plan, usize),
}

fn busy(h: &HistoryState) -> bool {
    h.pending_preferences != 0 || h.refresh_running || h.cleanup_running || h.integrity_running
}

impl App {
    pub(super) fn history_tag_rules(self: &Rc<Self>, undo: bool) {
        let (generation, previous) = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() {
                return;
            }
            if h.reviewing_auto_tags || busy(&h) {
                drop(h);
                return self.notify(Notice::Warning(Msg::HistoryBatchPending), None);
            }
            h.reviewing_auto_tags = true;
            (h.generation.load(Ordering::SeqCst), h.last_auto_tags.clone())
        };
        if undo {
            match previous {
                Some(batch) => self.confirm_auto_tags(generation, batch),
                None => self.end_tag_review(generation, Some(Msg::TagRulesUndoNone)),
            }
            return;
        }
        let path = self.history_index_path().with_file_name(RULES_FILE);
        let result = tag_rules::manage(self.mtm, &path);
        if !self.tag_review_current(generation) {
            return;
        }
        match result {
            Ok(Some(rules)) => self.review_auto_tags(generation, Review::Start(rules)),
            Ok(None) => self.end_tag_review(generation, None),
            Err(reason) => self.end_tag_review(generation, Some(reason)),
        }
    }

    fn tag_review_current(&self, generation: u64) -> bool {
        let mut h = self.history.borrow_mut();
        if h.window.is_none() || h.generation.load(Ordering::SeqCst) != generation {
            h.reviewing_auto_tags = false;
            return false;
        }
        true
    }

    fn end_tag_review(&self, generation: u64, warning: Option<Msg>) {
        self.history.borrow_mut().reviewing_auto_tags = false;
        if let Some(key) = warning {
            if self.tag_review_current(generation) {
                self.notify(Notice::Warning(key), None);
            }
        }
    }

    fn review_auto_tags(self: &Rc<Self>, generation: u64, review: Review) {
        let (shared, live) = {
            let h = self.history.borrow();
            (h.index.clone(), h.generation.clone())
        };
        user_initiated().exec_async(move || {
            let (mut plan, start) = match review {
                Review::Start(rules) => {
                    let state = shared.lock().unwrap_or_else(|p| p.into_inner());
                    let Some(index) = &state.index else {
                        return on_main(move |app| app.end_tag_review(generation, Some(Msg::TagRulesConflict)));
                    };
                    (rules.preview(&index.items), 0)
                }
                Review::Page(plan, start) => (plan, start),
            };
            let decoder = Thumbnailer::new(272);
            let images = plan.review_page(start, |path| {
                if live.load(Ordering::SeqCst) != generation {
                    return None;
                }
                make_thumbnail(
                    &ThumbRequest { path: path.to_owned(), kind: ItemKind::Screenshot, key: String::new() },
                    &decoder,
                )
            });
            on_main(move |app| {
                if !app.tag_review_current(generation) {
                    return;
                }
                if images.is_empty() {
                    return app.end_tag_review(generation, Some(Msg::TagRulesEmpty));
                }
                let end = start + images.len();
                let answer = tag_rules::review(app.mtm, &mut plan, start, &images);
                if !app.tag_review_current(generation) {
                    return;
                }
                match answer {
                    Choice::Next if end < plan.rows().len() => {
                        app.review_auto_tags(generation, Review::Page(plan, end))
                    }
                    Choice::Previous if start >= Plan::PAGE => {
                        app.review_auto_tags(generation, Review::Page(plan, start - Plan::PAGE))
                    }
                    Choice::Confirm if end == plan.rows().len() => match plan.finish() {
                        Some(batch) => app.confirm_auto_tags(generation, Arc::new(batch)),
                        None => app.end_tag_review(generation, Some(Msg::TagRulesSkipped)),
                    },
                    _ => app.end_tag_review(generation, None),
                }
            });
        });
    }

    fn confirm_auto_tags(&self, generation: u64, batch: Arc<Batch>) {
        if !tag_rules::confirm(self.mtm, &batch) {
            return self.end_tag_review(generation, None);
        }
        if !self.tag_review_current(generation) {
            return;
        }
        let (shared, live) = {
            let mut h = self.history.borrow_mut();
            h.reviewing_auto_tags = false;
            if busy(&h) {
                drop(h);
                return self.notify(Notice::Warning(Msg::HistoryBatchPending), None);
            }
            h.pending_preferences += 1;
            (h.index.clone(), h.generation.clone())
        };
        let path = self.history_index_path();
        preference_queue().exec_async(move || {
            let result = {
                let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                let saved = state
                    .index
                    .as_mut()
                    .filter(|_| live.load(Ordering::SeqCst) == generation)
                    .ok_or(Error::Conflict)
                    .and_then(|index| batch.apply(index, &path).map(|undo| (undo, index.items.clone())));
                saved.map(|(undo, items)| {
                    state.revision += 1;
                    (undo, (items, state.revision))
                })
            };
            on_main(move |app| {
                let current = {
                    let mut h = app.history.borrow_mut();
                    h.pending_preferences -= 1;
                    h.window.is_some() && h.generation.load(Ordering::SeqCst) == generation
                };
                match result {
                    Ok((undo, snapshot)) => {
                        let key = if undo.is_some() { Msg::TagRulesDone } else { Msg::TagRulesUndone };
                        app.history.borrow_mut().last_auto_tags = undo.map(Arc::new);
                        app.history_loaded(snapshot);
                        if current {
                            app.notify(Notice::Success(key), None);
                        }
                    }
                    Err(error) if current => {
                        let key = if error == Error::Conflict { Msg::TagRulesConflict } else { Msg::TagRulesWrite };
                        app.notify(Notice::Error(key), None);
                    }
                    _ => {}
                }
            });
        });
    }
}
