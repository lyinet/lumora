//! Explicit, local copies of completed exports. Only the file URL goes on the
//! pasteboard. Persisted manifests, not history rows, own their lifecycle.

use std::path::PathBuf;
use std::rc::Rc;

use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use lumora_core::history;
use lumora_core::i18n::{tr, trf, Msg};
use lumora_core::share::{
    LocalFileShareAdapter, LocalShare, ShareAdapter, ShareError, ShareLink, ShareOptions, SharePolicy, SharePrivacy,
    ShareSource, DEFAULT_EXPIRATION_SECS,
};
use lumora_core::Rect;
use lumora_ui::util;
use objc2::MainThreadOnly;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertThirdButtonReturn, NSApplication, NSPopUpButton};
use objc2_foundation::NSString;

use crate::app::{on_main, App, Notice};
use crate::system;

const HOUR: u64 = 3600;

fn privacy_label(privacy: SharePrivacy) -> &'static str {
    tr(match privacy {
        SharePrivacy::Private => Msg::SharePrivacyPrivate,
        SharePrivacy::Public => Msg::SharePrivacyPublic,
    })
}

fn link_label(share: &LocalShare, now: u64) -> String {
    let link = &share.link;
    let remaining = match link.expires_at {
        None => tr(Msg::ShareExpirationNever).to_string(),
        Some(end) if end <= now => tr(Msg::ShareExpired).to_string(),
        Some(end) => trf(Msg::ShareRemaining, &[&(end - now).div_ceil(60)]),
    };
    format!("{} · {} · {}", privacy_label(link.privacy), remaining, share.file_name)
}

impl App {
    /// While Lumora is closed, direct filesystem access remains subject to
    /// Unix permissions. Sweep at startup and retry on the next timer tick.
    pub fn start_share_cleanup(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let sweep = move || {
            let Some(app) = weak.upgrade() else { return false };
            let now = system::unix_now();
            if app.next_share_cleanup.get().is_some_and(|due| due <= now) {
                app.share_io(
                    None,
                    move |store| store.purge_and_next(now),
                    |app, (_, next)| app.next_share_cleanup.set(next),
                );
            }
            true
        };
        sweep();
        util::schedule_timer(60.0, true, sweep);
    }

    fn share_io<T: Send + 'static>(
        &self,
        failure: Option<Msg>,
        work: impl FnOnce(&LocalFileShareAdapter) -> Result<T, ShareError> + Send + 'static,
        done: impl FnOnce(&Rc<Self>, T) + Send + 'static,
    ) {
        if !self.home.is_absolute() || self.home == std::path::Path::new("/tmp") {
            if let Some(message) = failure {
                self.notify(Notice::Error(message), None);
            }
            return;
        }
        if self.share_busy.replace(true) {
            if failure.is_some() {
                self.notify(Notice::Warning(Msg::ShareBusy), None);
            }
            return;
        }
        let root = history::support_dir(&self.home).join("Shares");
        DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(DispatchQoS::UserInitiated)).exec_async(
            move || {
                let store = LocalFileShareAdapter::new(root).with_policy(SharePolicy {
                    require_private: false,
                    max_lifetime_secs: Some(DEFAULT_EXPIRATION_SECS),
                });
                let result = work(&store);
                on_main(move |app| {
                    app.share_busy.set(false);
                    match result {
                        Ok(value) => done(app, value),
                        Err(ShareError::Expired) => app.notify(Notice::Warning(Msg::ShareExpired), None),
                        Err(_) => {
                            if let Some(message) = failure {
                                app.notify(Notice::Error(message), None);
                            }
                        }
                    }
                });
            },
        );
    }

    fn choose_share(&self, title: Msg, detail: &str, rows: &[String], manage: bool) -> Option<(usize, bool)> {
        NSApplication::sharedApplication(self.mtm).activate();
        let alert = NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str(tr(title)));
        alert.setInformativeText(&NSString::from_str(detail));
        let picker = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(self.mtm),
            util::cg_rect(Rect::new(0.0, 0.0, 380.0, 28.0)),
            false,
        );
        for row in rows {
            picker.addItemWithTitle(&NSString::from_str(row));
        }
        picker.selectItemAtIndex(0);
        alert.setAccessoryView(Some(&picker));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ShareCopyLink)));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
        if manage {
            alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ShareRevoke))).setHasDestructiveAction(true);
        }
        let response = alert.runModal();
        let revoke = manage && response == NSAlertThirdButtonReturn;
        if response != NSAlertFirstButtonReturn && !revoke {
            return None;
        }
        let index = usize::try_from(picker.indexOfSelectedItem()).ok()?;
        (index < rows.len()).then_some((index, revoke))
    }

    pub fn share_capture(self: &Rc<Self>, path: PathBuf) {
        let Some(name) = path.file_name() else { return };
        // Default to an owner-only copy in this UI. Public is an explicit choice.
        let mut options = Vec::new();
        let mut rows = Vec::new();
        for privacy in [SharePrivacy::Private, SharePrivacy::Public] {
            for (seconds, label) in [(DEFAULT_EXPIRATION_SECS, Msg::ShareExpirationDefault), (HOUR, Msg::ShareOneHour)]
            {
                options.push(ShareOptions { privacy, expires_in_secs: Some(seconds) });
                rows.push(format!("{} · {}", privacy_label(privacy), tr(label)));
            }
        }
        let detail = trf(Msg::ShareLocalDetail, &[&name.to_string_lossy()]);
        let Some((index, _)) = self.choose_share(Msg::ShareLocal, &detail, &rows, false) else { return };
        let options = options[index];
        self.share_io(
            Some(Msg::ToastShareFailed),
            move |store| store.publish(&ShareSource::from_capture(&path)?, options),
            |app, link| {
                if let Some(end) = link.expires_at {
                    app.next_share_cleanup.set(Some(app.next_share_cleanup.get().map_or(end, |old| old.min(end))));
                }
                Self::copy_share(app, link);
            },
        );
    }

    fn copy_share(app: &Rc<Self>, link: ShareLink) {
        let notice = if link.is_expired(system::unix_now()) {
            Notice::Warning(Msg::ShareExpired)
        } else if lumora_capture::clipboard::copy_text(&link.url) {
            Notice::Success(Msg::ShareCopied)
        } else {
            // Keep the managed copy so a failed pasteboard write is recoverable.
            Notice::Warning(Msg::ShareCopyFailed)
        };
        app.notify(notice, None);
    }

    pub fn manage_shares(self: &Rc<Self>) {
        self.share_io(Some(Msg::ShareUnavailable), LocalFileShareAdapter::list, |app, shares| {
            if shares.is_empty() {
                app.notify(Notice::Warning(Msg::ShareEmpty), None);
                return;
            }
            let now = system::unix_now();
            // NSPopUpButton removes duplicate titles. Number even identical names.
            let rows: Vec<_> = shares
                .iter()
                .enumerate()
                .map(|(index, share)| format!("{}. {}", index + 1, link_label(share, now)))
                .collect();
            let Some((index, revoke)) = app.choose_share(Msg::ShareManage, tr(Msg::ShareManageDetail), &rows, true)
            else {
                return;
            };
            let share = &shares[index];
            let link = share.link.clone();
            if revoke {
                if util::confirm_alert(
                    app.mtm,
                    &trf(Msg::ShareRevokeTitle, &[&share.file_name]),
                    tr(Msg::ShareManageDetail),
                    tr(Msg::ShareRevoke),
                    tr(Msg::HistoryCancel),
                ) {
                    app.share_io(
                        Some(Msg::ShareRevokeFailed),
                        move |store| store.revoke(&link),
                        |app, ()| app.notify(Notice::Success(Msg::ToastShareRevoked), None),
                    );
                }
            } else {
                app.share_io(
                    Some(Msg::ShareUnavailable),
                    move |store| {
                        store.validate_at(&link, system::unix_now())?;
                        Ok(link)
                    },
                    Self::copy_share,
                );
            }
        });
    }
}
