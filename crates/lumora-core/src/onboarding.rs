//! Screen Recording onboarding. The host owns the system calls and the
//! window lifetime. Opening the guide never requests permission.
use std::borrow::Cow;

use crate::hotkey::{Hotkey, Modifiers};
use crate::i18n::{Language, Msg};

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
    #[inline]
    pub fn new(step: Step, language: Language, shortcut: Option<Hotkey>) -> Self {
        Self { step, language, shortcut: shortcut.filter(|_| step.allowed()) }
    }

    pub fn language(self) -> Language {
        self.language
    }

    /// A shortcut edit affects only the capture hint. Moving between two
    /// denied steps keeps the Finder hint, even though the buttons change.
    #[inline]
    pub fn changes_from(self, previous: Option<Self>) -> Changes {
        let Some(previous) = previous else {
            return Changes {
                fixed_text: true,
                status_text: true,
                action_hint: true,
                dismiss_title: true,
                controls: true,
            };
        };
        let language = previous.language != self.language;
        let step = previous.step != self.step;
        let access = previous.step.allowed() != self.step.allowed();
        Changes {
            fixed_text: language,
            status_text: language || step,
            action_hint: language || access || previous.shortcut != self.shortcut,
            dismiss_title: language || access,
            controls: step,
        }
    }

    pub fn menu_hint(self) -> String {
        self.menu_hint_text().into()
    }

    pub fn action_hint(self) -> String {
        self.action_hint_text().into_owned()
    }

    /// The guide only needs to borrow this until the native control copies it.
    pub fn menu_hint_text(self) -> &'static str {
        hints(self.language).menu
    }

    /// Borrow the common binding too, but only if it was actually registered.
    #[inline]
    pub fn action_hint_text(self) -> Cow<'static, str> {
        if !self.step.allowed() {
            return Cow::Borrowed(Msg::OnboardingFinder.text(self.language));
        }
        let text = hints(self.language);
        match self.shortcut {
            None => Cow::Borrowed(text.unbound),
            Some(key) if key.modifiers == Modifiers::OPTION.union(Modifiers::SHIFT) && key.key.label == "4" => {
                Cow::Borrowed(text.option_shift_4)
            }
            Some(key) => Cow::Owned(with_shortcut(text.shortcut, key.modifiers, key.key.label)),
        }
    }
}

struct Hints {
    menu: &'static str,
    unbound: &'static str,
    option_shift_4: &'static str,
    shortcut: (&'static str, &'static str),
}

const fn utf8(bytes: &[u8]) -> &str {
    match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => panic!("invalid UTF-8 in onboarding hint"),
    }
}

// Split on the ASCII marker at compile time. Either placeholder can come
// first. Slice the bytes because str::split_at isn't const on Rust 1.80.
const fn split_hint(text: &str, digit: u8) -> (&str, &str) {
    let bytes = text.as_bytes();
    let mut rest = bytes;
    while let [_, tail @ ..] = rest {
        if let [b'{', n, b'}', suffix @ ..] = rest {
            if *n == digit {
                return (utf8(bytes.split_at(bytes.len() - rest.len()).0), utf8(suffix));
            }
        }
        rest = tail;
    }
    panic!("missing onboarding placeholder")
}

const fn insert_arg<const N: usize>(template: &str, digit: u8, label: &str) -> [u8; N] {
    let (before, after) = split_hint(template, digit);
    let mut bytes = [0; N];
    let mut i = 0;
    let parts = [before, label, after];
    let mut rest = parts.as_slice();
    while let [part, tail @ ..] = rest {
        let mut j = 0;
        while j < part.len() {
            bytes[i] = part.as_bytes()[j];
            i += 1;
            j += 1;
        }
        rest = tail;
    }
    bytes
}

fn hints(language: Language) -> &'static Hints {
    macro_rules! filled {
        ($template:expr, $digit:expr, $label:expr) => {{
            const TEMPLATE: &str = $template;
            const LABEL: &str = $label;
            const LEN: usize = TEMPLATE.len() - "{0}".len() + LABEL.len();
            const BYTES: [u8; LEN] = insert_arg(TEMPLATE, $digit, LABEL);
            utf8(&BYTES)
        }};
    }
    macro_rules! localized {
        ($lang:expr) => {{
            const AREA: &str = Msg::CaptureArea.text($lang);
            const SHORTCUT: &str = filled!(Msg::OnboardingShortcut.text($lang), b'0', AREA);
            const HINTS: Hints = Hints {
                menu: filled!(Msg::OnboardingMenu.text($lang), b'0', Msg::PermissionMenu.text($lang)),
                unbound: filled!(Msg::OnboardingNoShortcut.text($lang), b'0', AREA),
                option_shift_4: filled!(SHORTCUT, b'1', "⌥⇧4"),
                shortcut: split_hint(SHORTCUT, b'1'),
            };
            &HINTS
        }};
    }
    match language {
        Language::En => localized!(Language::En),
        Language::ZhHans => localized!(Language::ZhHans),
        Language::ZhHant => localized!(Language::ZhHant),
    }
}

fn with_shortcut((prefix, suffix): (&str, &str), modifiers: Modifiers, label: &str) -> String {
    let mut text = String::with_capacity(prefix.len() + "⌃⌥⇧⌘".len() + label.len() + suffix.len());
    text.push_str(prefix);
    modifiers.push_symbols(&mut text);
    text.push_str(label);
    text.push_str(suffix);
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::format_args_into;

    fn capture_hint(lang: Language, key: Option<Hotkey>) -> Cow<'static, str> {
        Presentation::new(Step::Ready, lang, key).action_hint_text()
    }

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
            for binding in ["⌥⇧4", "cmd+shift+8", "ctrl+option+shift+cmd+a", "cmd+space", "ctrl+F12"] {
                let key = binding.parse().unwrap();
                let expected = format_args_into(Msg::OnboardingShortcut.text(lang), &[&action, &key]);
                assert_eq!(capture_hint(lang, Some(key)), expected);
            }
        }
    }

    #[test]
    fn reversed_placeholders_preserve_utf8() {
        const TEXT: &str = "{1} → {0}。";
        const LABEL: &str = "擷取區域";
        const BYTES: [u8; TEXT.len() - "{0}".len() + LABEL.len()] = insert_arg(TEXT, b'0', LABEL);
        const BOUND: [u8; BYTES.len() - "{1}".len() + "⌥⇧4".len()] = insert_arg(utf8(&BYTES), b'1', "⌥⇧4");
        assert_eq!(utf8(&BOUND), format!("⌥⇧4 → {LABEL}。"));
        let key: Hotkey = "cmd+shift+8".parse().unwrap();
        assert_eq!(
            with_shortcut(split_hint(utf8(&BYTES), b'1'), key.modifiers, key.key.label),
            format!("{key} → {LABEL}。")
        );
    }

    #[test]
    fn only_visible_custom_shortcuts_need_owned_text() {
        let key = Some("cmd+shift+8".parse().unwrap());
        let default = Some(crate::Action::CaptureArea.default_shortcut().parse().unwrap());
        for lang in Language::ALL {
            for step in [Step::Intro, Step::Requesting, Step::Settings, Step::Granted, Step::Ready] {
                let guide = Presentation::new(step, lang, key);
                assert_eq!(guide.menu_hint_text(), guide.menu_hint());
                assert_eq!(matches!(guide.action_hint_text(), Cow::Owned(_)), step.allowed());
                assert!(matches!(Presentation::new(step, lang, None).action_hint_text(), Cow::Borrowed(_)));
                let bound = Presentation::new(step, lang, default).action_hint_text();
                assert!(matches!(bound, Cow::Borrowed(_)));
                if !step.allowed() {
                    assert_eq!(bound, Msg::OnboardingFinder.text(lang));
                }
            }
        }
    }

    #[test]
    fn shortcut_hint_matches_the_displayed_binding() {
        for lang in Language::ALL {
            for binding in ["alt+shift+4", "cmd+shift+4", "option+shift+3", "ctrl+alt+shift+4"] {
                let hotkey: Hotkey = binding.parse().unwrap();
                let hint = capture_hint(lang, Some(hotkey));
                assert_eq!(matches!(hint, Cow::Borrowed(_)), binding == "alt+shift+4");
                assert!(hint.contains(&hotkey.to_string()));
            }
            // A public Key can carry a different display label for the same physical code.
            let mut key: Hotkey = "option+shift+4".parse().unwrap();
            key.key.label = "四";
            assert!(capture_hint(lang, Some(key)).contains("⌥⇧四"));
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
