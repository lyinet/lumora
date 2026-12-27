//! Screen Recording onboarding. The host owns the system calls and the
//! window lifetime. Opening the guide never requests permission.
use crate::hotkey::Hotkey;
use crate::i18n::{format_args_into, Language, Msg};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    Quiet,
    Guide,
    Feedback,
}

impl Launch {
    /// Login items don't need to touch the capture subsystem at all.
    pub fn decide(at_login: bool, preflight: impl FnOnce() -> bool) -> Self {
        if at_login {
            Self::Quiet
        } else if preflight() {
            Self::Feedback
        } else {
            Self::Guide
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Intro,
    Requesting,
    Settings,
    Granted,
    Ready,
}

impl Step {
    pub fn open(allowed: bool) -> Self {
        if allowed {
            Self::Ready
        } else {
            Self::Intro
        }
    }

    /// A system dialog can run a nested event loop. Accept its result only
    /// while still waiting, never over a newer positive preflight.
    pub fn resolved(self, allowed: bool) -> Self {
        match self {
            Self::Requesting if allowed => Self::Granted,
            Self::Requesting => Self::Settings,
            _ => self,
        }
    }

    /// Recheck on return from Settings, explicit refresh, or a fresh capture
    /// attempt. Regaining focus may precede the system prompt's completion.
    pub fn checked(self, allowed: bool) -> Self {
        match (self, allowed) {
            (Self::Ready, true) => Self::Ready,
            (_, true) => Self::Granted,
            (Self::Intro | Self::Requesting, false) => self,
            (_, false) => Self::Settings,
        }
    }

    pub fn labels(self) -> (Msg, Msg) {
        match self {
            Self::Intro => (Msg::OnboardingRequired, Msg::OnboardingAsk),
            Self::Requesting => (Msg::OnboardingWaiting, Msg::OnboardingPrompt),
            Self::Settings => (Msg::OnboardingMissing, Msg::OnboardingSettings),
            Self::Granted => (Msg::OnboardingAllowed, Msg::OnboardingDone),
            Self::Ready => (Msg::OnboardingAllowed, Msg::OnboardingReady),
        }
    }

    pub fn allowed(self) -> bool {
        matches!(self, Self::Granted | Self::Ready)
    }
}

/// All inputs that can change the guide's text and buttons. Compare this
/// before formatting strings or updating AppKit, including on settings edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Presentation {
    pub step: Step,
    language: Language,
    shortcut: Option<Hotkey>,
}

impl Presentation {
    pub fn new(step: Step, language: Language, shortcut: Option<Hotkey>) -> Self {
        Self { step, language, shortcut: shortcut.filter(|_| step.allowed()) }
    }

    pub fn menu_hint(self) -> String {
        format_args_into(Msg::OnboardingMenu.text(self.language), &[&Msg::PermissionMenu.text(self.language)])
    }

    pub fn action_hint(self) -> String {
        if self.step.allowed() {
            capture_hint(self.language, self.shortcut)
        } else {
            Msg::OnboardingFinder.text(self.language).into()
        }
    }
}

/// Use the configured, successfully registered binding. The menu works even
/// when the user cleared the shortcut or another app owns it.
fn capture_hint(lang: Language, shortcut: Option<Hotkey>) -> String {
    let action = Msg::CaptureArea.text(lang);
    match shortcut {
        Some(key) => format_args_into(Msg::OnboardingShortcut.text(lang), &[&action, &key]),
        None => format_args_into(Msg::OnboardingNoShortcut.text(lang), &[&action]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_is_silent_and_manual_launch_checks_once() {
        assert_eq!(Launch::decide(true, || panic!("unexpected preflight")), Launch::Quiet);
        for allowed in [false, true] {
            let mut count = 0;
            let launch = Launch::decide(false, || {
                count += 1;
                allowed
            });
            assert_eq!(count, 1);
            assert_eq!(launch, if allowed { Launch::Feedback } else { Launch::Guide });
        }
    }

    #[test]
    fn denied_then_enabled_and_revoked() {
        assert_eq!(Step::open(false).checked(false), Step::Intro);
        let denied = Step::Requesting.resolved(false);
        assert_eq!(denied, Step::Settings);
        assert_eq!(denied.checked(false), denied);
        assert_eq!(denied.checked(true), Step::Granted);
        assert_eq!(Step::Granted.checked(false), denied);
        assert_eq!(Step::Ready.checked(false), denied);
    }

    #[test]
    fn focus_and_late_callbacks_do_not_undo_a_grant() {
        assert_eq!(Step::Requesting.checked(false), Step::Requesting);
        assert_eq!(Step::Requesting.resolved(true), Step::Granted);
        let granted = Step::Requesting.checked(true);
        assert_eq!(granted.resolved(false), Step::Granted);
        assert_eq!(Step::Settings.resolved(true), Step::Settings);
        assert_eq!(Step::open(false).resolved(true), Step::Intro);
    }

    #[test]
    fn existing_access_does_not_suggest_a_restart() {
        let step = Step::open(true).checked(true);
        assert!(step.allowed());
        assert_eq!(step.labels(), (Msg::OnboardingAllowed, Msg::OnboardingReady));
        assert_ne!(step.labels(), Step::Granted.labels());
    }

    #[test]
    fn presentation_changes_only_for_visible_edits() {
        let key = Some("cmd+shift+8".parse().unwrap());
        let intro = Presentation::new(Step::Intro, Language::En, None);
        assert_eq!(intro, Presentation::new(Step::Intro, Language::En, key));
        assert_ne!(intro, Presentation::new(Step::Requesting, Language::En, key));
        assert_ne!(intro, Presentation::new(Step::Intro, Language::ZhHans, key));
        for lang in Language::ALL {
            let ready = Presentation::new(Step::Ready, lang, key);
            assert_ne!(ready, Presentation::new(Step::Ready, lang, None));
            assert!(ready.menu_hint().contains(Msg::PermissionMenu.text(lang)));
            assert_eq!(ready.action_hint(), capture_hint(lang, key));
            assert_eq!(Presentation::new(Step::Intro, lang, key).action_hint(), Msg::OnboardingFinder.text(lang));
        }
    }

    #[test]
    fn custom_shortcut_and_menu_fallback_in_every_language() {
        let key: Hotkey = "cmd+shift+8".parse().unwrap();
        for lang in Language::ALL {
            let hint = capture_hint(lang, Some(key));
            assert!(hint.contains(&key.to_string()));
            assert!(!hint.contains("⌥⇧4"));
            let fallback = capture_hint(lang, None);
            assert!(fallback.contains(Msg::CaptureArea.text(lang)));
            assert!(!fallback.contains(&key.to_string()));
            assert!(!fallback.contains('{'));
        }
    }
}
