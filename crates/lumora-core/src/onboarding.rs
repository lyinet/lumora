//! Screen Recording onboarding. The host owns the system calls and the
//! window lifetime. Opening the guide never requests permission.
use std::fmt::Write;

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

/// Groups of guide controls that need new values on this refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Changes {
    pub fixed_text: bool,
    pub status_text: bool,
    pub action_hint: bool,
    pub dismiss_title: bool,
    pub controls: bool,
}

impl Presentation {
    pub fn new(step: Step, language: Language, shortcut: Option<Hotkey>) -> Self {
        Self { step, language, shortcut: shortcut.filter(|_| step.allowed()) }
    }

    pub fn language(self) -> Language {
        self.language
    }

    /// A shortcut edit affects only the capture hint. Moving between two
    /// denied steps keeps the Finder hint, even though the buttons change.
    pub fn changes_from(self, previous: Option<Self>) -> Changes {
        let language = previous.map(|p| p.language) != Some(self.language);
        let step = previous.map(|p| p.step) != Some(self.step);
        let access = previous.map(|p| p.step.allowed()) != Some(self.step.allowed());
        Changes {
            fixed_text: language,
            status_text: language || step,
            action_hint: language || access || previous.and_then(|p| p.shortcut) != self.shortcut,
            dismiss_title: language || access,
            controls: step,
        }
    }

    pub fn menu_hint(self) -> String {
        hint(Msg::OnboardingMenu.text(self.language), Msg::PermissionMenu.text(self.language), None)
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
    let msg = if shortcut.is_some() { Msg::OnboardingShortcut } else { Msg::OnboardingNoShortcut };
    hint(msg.text(lang), Msg::CaptureArea.text(lang), shortcut)
}

// Each guide template inserts one menu label and, optionally, one shortcut.
// Allocate the result once and let Hotkey render its own symbols.
fn hint(template: &str, label: &str, shortcut: Option<Hotkey>) -> String {
    if let Some((prefix, rest)) = template.split_once("{0}") {
        let Some(key) = shortcut else {
            return [prefix, label, rest].concat();
        };
        if let Some((middle, suffix)) = rest.split_once("{1}") {
            // Up to four modifier symbols plus the key label.
            let capacity = template.len() + label.len() + "⌃⌥⇧⌘".len() + key.key.label.len();
            let mut text = String::with_capacity(capacity);
            text.push_str(prefix);
            text.push_str(label);
            text.push_str(middle);
            write!(text, "{key}").expect("writing to a String cannot fail");
            text.push_str(suffix);
            return text;
        }
    }
    // A translation can put the shortcut before the menu label.
    match shortcut {
        Some(key) => format_args_into(template, &[&label, &key]),
        None => format_args_into(template, &[&label]),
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
    fn every_refresh_updates_exactly_the_affected_groups() {
        let keys = [None, Some("cmd+shift+8".parse().unwrap()), Some("option+shift+4".parse().unwrap())];
        let mut states = Vec::new();
        for language in Language::ALL {
            for step in [Step::Intro, Step::Requesting, Step::Settings, Step::Granted, Step::Ready] {
                for key in keys {
                    states.push(Presentation::new(step, language, key));
                }
            }
        }
        for previous in std::iter::once(None).chain(states.iter().copied().map(Some)) {
            for &next in &states {
                let changes = next.changes_from(previous);
                let differs = |value: fn(Presentation) -> String| previous.map(value).as_ref() != Some(&value(next));
                let fixed_text = differs(Presentation::menu_hint);
                // Refresh the entire language even when two translations
                // share a string (e.g. Done in simplified and traditional Chinese).
                let status_text = fixed_text || differs(|p| p.step.labels().1.text(p.language()).into());
                let action_hint = fixed_text || differs(Presentation::action_hint);
                let dismiss_title = fixed_text
                    || differs(|p| {
                        let msg = if p.step.allowed() { Msg::OnboardingFinish } else { Msg::NotNow };
                        msg.text(p.language()).into()
                    });
                let controls = previous.map(|p| p.step) != Some(next.step);
                let expected = Changes { fixed_text, status_text, action_hint, dismiss_title, controls };
                assert_eq!(changes, expected, "{previous:?} → {next:?}");
            }
        }
    }

    #[test]
    fn hint_substitutions_match_the_general_formatter() {
        for lang in Language::ALL {
            let action = Msg::CaptureArea.text(lang);
            let menu = format_args_into(Msg::OnboardingMenu.text(lang), &[&Msg::PermissionMenu.text(lang)]);
            let fallback = format_args_into(Msg::OnboardingNoShortcut.text(lang), &[&action]);
            assert_eq!(Presentation::new(Step::Intro, lang, None).menu_hint(), menu);
            assert_eq!(capture_hint(lang, None), fallback);
            for binding in ["⌥⇧4", "cmd+shift+8", "ctrl+option+shift+cmd+a"] {
                let key = binding.parse().unwrap();
                let expected = format_args_into(Msg::OnboardingShortcut.text(lang), &[&action, &key]);
                assert_eq!(capture_hint(lang, Some(key)), expected);
                assert_eq!(hint("{1} → {0}", action, Some(key)), format!("{key} → {action}"));
            }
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
