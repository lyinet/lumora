//! Prepare the queue once, then decode just the current screenshot. Neither
//! file decoding nor a modal dialog holds the shared history lock.
use super::*;
use history::inbox::{Error, Inbox};
use lumora_ui::history_window::inbox::{self, Response};

enum Review {
    Start(u64),
    Continue(Inbox),
}

impl App {
    pub(super) fn history_inbox(&self) {
        let (generation, shown) = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() {
                return;
            }
            if h.reviewing_inbox
                || h.pending_preferences != 0
                || h.refresh_running
                || h.cleanup_running
                || h.integrity_running
            {
                drop(h);
                return self.notify(Notice::Warning(Msg::HistoryBatchPending), None);
            }
            h.reviewing_inbox = true;
            (h.generation.load(Ordering::SeqCst), h.snapshot_revision)
        };
        self.review_inbox(generation, Review::Start(shown));
    }

    fn review_inbox(&self, generation: u64, review: Review) {
        let (shared, live) = {
            let h = self.history.borrow();
            (h.index.clone(), h.generation.clone())
        };
        user_initiated().exec_async(move || {
            if live.load(Ordering::SeqCst) != generation {
                return;
            }
            let draft = match review {
                Review::Start(shown) => {
                    let state = shared.lock().unwrap_or_else(|p| p.into_inner());
                    state.index.as_ref().filter(|_| state.revision == shown).and_then(|idx| Inbox::new(idx).ok())
                }
                Review::Continue(queue) => Some(queue),
            };
            let image = draft.as_ref().and_then(Inbox::current).and_then(|shot| {
                shot.preview(|path| {
                    make_thumbnail(
                        &ThumbRequest { path: path.to_owned(), kind: ItemKind::Screenshot, key: String::new() },
                        &Thumbnailer::new(1080),
                    )
                })
            });
            on_main(move |app| {
                let current = || {
                    let h = app.history.borrow();
                    h.window.is_some() && h.generation.load(Ordering::SeqCst) == generation
                };
                if !current() {
                    return;
                }
                let Some(mut queue) = draft else {
                    app.history.borrow_mut().reviewing_inbox = false;
                    return app.notify(Notice::Warning(Msg::InboxConflict), None);
                };
                let answer = inbox::review(app.mtm, &mut queue, image.as_ref());
                if !current() {
                    return;
                }
                if matches!(answer, Ok(Response::Move)) {
                    return app.review_inbox(generation, Review::Continue(queue));
                }
                app.history.borrow_mut().reviewing_inbox = false;
                match answer {
                    Err(_) => app.notify(Notice::Warning(Msg::InboxConflict), None),
                    Ok(Response::Save) if queue.changed() != 0 => {
                        app.history_save_preferences(
                            Msg::InboxWriteFailed,
                            PreferenceEdit::Inbox,
                            move |index, file| match queue.save(index, file) {
                                Ok(count) => Ok(count),
                                Err(Error::Conflict) => Ok(0),
                                Err(_) => Err(std::io::Error::other("inbox write failed")),
                            },
                        );
                    }
                    _ => {}
                }
            });
        });
    }
}
