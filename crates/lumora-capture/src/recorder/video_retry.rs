//! A single delayed attempt on the existing serial recording queue.
//! The timer owns no sample. Replacing the slot releases the old surface.

use std::time::Duration;

/// About half a frame interval at 60 fps.
pub(crate) const VIDEO_RETRY_DELAY: Duration = Duration::from_millis(8);

pub(crate) struct VideoRetry<T> {
    latest: Option<T>,
    scheduled: bool,
}

impl<T> VideoRetry<T> {
    pub(crate) fn new() -> Self {
        Self { latest: None, scheduled: false }
    }

    /// Called after each complete video frame's first write attempt.
    /// Return true only when the caller needs to schedule a timer.
    pub(crate) fn on_frame(&mut self, busy: bool, retain: impl FnOnce() -> T) -> bool {
        // A newer successful write supersedes any queued frame. Leave the
        // outstanding timer armed so a later busy frame can reuse it.
        self.latest = busy.then(retain);
        if !busy || self.scheduled {
            return false;
        }
        self.scheduled = true;
        true
    }

    /// Consume the timer even if the input is still busy. Only a new
    /// complete frame may arm another attempt.
    pub(crate) fn take(&mut self) -> Option<T> {
        self.scheduled = false;
        self.latest.take()
    }
}
