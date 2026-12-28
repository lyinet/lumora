//! cargo bench --locked -j 1 -p lumora-core --bench onboarding_refresh
//! --fourth and --fifth compare the third pass with the working tree in four
//! or five rounds. See docs/performance.md for the paired BD4 vs BD5 run.
//! Compare the two guide hints before NSString conversion, without AppKit or TCC.
use std::borrow::Cow;
use std::fmt::Write;
use std::hint::black_box;
use std::time::Instant;

use lumora_core::hotkey::Hotkey;
use lumora_core::i18n::{format_args_into, Language, Msg};
use lumora_core::onboarding::{Presentation, Step};

#[derive(Clone, Copy)]
struct Event {
    open: bool,
    step: Step,
    lang: Language,
    key: Option<Hotkey>,
}

// 071f6c2 already skips identical presentations, including hidden shortcut edits.
fn old_hints(event: Event) -> (String, String) {
    let lang = event.lang;
    let menu = format_args_into(Msg::OnboardingMenu.text(lang), &[&Msg::PermissionMenu.text(lang)]);
    if !event.step.allowed() {
        return (menu, Msg::OnboardingFinder.text(lang).into());
    }
    let action = Msg::CaptureArea.text(lang);
    let hint = match event.key {
        Some(key) => format_args_into(Msg::OnboardingShortcut.text(lang), &[&action, &key]),
        None => format_args_into(Msg::OnboardingNoShortcut.text(lang), &[&action]),
    };
    (menu, hint)
}

// Frozen third-pass formatter (958e305). Both refresh paths skip identical
// presentations and update only the affected groups.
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

const ORIGINAL: u8 = 2;
const THIRD: u8 = 3;
const FOURTH: u8 = 4;
const FIFTH: u8 = 5;

fn replay<const PASS: u8>(events: &[Event], mut emit: impl FnMut(&str, &str)) {
    let mut rendered = None;
    let (mut menu, mut action) = (Cow::Borrowed(""), Cow::Borrowed(""));
    for &event in events {
        if event.open {
            rendered = None;
        }
        let next = Presentation::new(event.step, event.lang, event.key);
        let previous = rendered.replace(next);
        if previous == Some(next) {
            emit(&menu, &action);
            continue;
        }
        if PASS == ORIGINAL {
            let (m, a) = old_hints(event);
            (menu, action) = (Cow::Owned(m), Cow::Owned(a));
        } else {
            let changes = next.changes_from(previous);
            if changes.fixed_text {
                menu = if PASS == THIRD {
                    Cow::Owned(hint(Msg::OnboardingMenu.text(event.lang), Msg::PermissionMenu.text(event.lang), None))
                } else {
                    Cow::Borrowed(next.menu_hint_text())
                };
            }
            if changes.action_hint {
                action = if PASS == THIRD {
                    Cow::Owned(if event.step.allowed() {
                        capture_hint(event.lang, event.key)
                    } else {
                        Msg::OnboardingFinder.text(event.lang).into()
                    })
                } else {
                    next.action_hint_text()
                };
            }
        }
        emit(&menu, &action);
    }
}

fn elapsed<const PASS: u8>(events: &[Event]) -> u128 {
    let start = Instant::now();
    replay::<PASS>(black_box(events), |menu, action| {
        black_box((menu, action));
    });
    start.elapsed().as_nanos()
}

fn verify<const PASS: u8>(events: &[Event]) {
    let mut inputs = events.iter();
    replay::<PASS>(events, |menu, action| {
        let (m, a) = old_hints(*inputs.next().unwrap());
        assert_eq!((menu, action), (m.as_str(), a.as_str()));
    });
    assert!(inputs.next().is_none());
}

fn measure<const A: u8, const B: u8>(case: &str, lang: &str, events: &[Event], bench: bool) {
    verify::<A>(events);
    verify::<B>(events);

    let (rounds, warmups, samples) = match (bench, B) {
        (false, _) => (1, 0, 1),
        (true, FOURTH) => (4, 3, 21),
        (true, FIFTH) => (5, 3, 21),
        (true, _) => (3, 3, 21),
    };
    for round in 1..=rounds {
        for order in ["AB", "BA"] {
            let mut times = [Vec::with_capacity(samples), Vec::with_capacity(samples)];
            for i in 0..warmups + samples {
                let pair = if order == "AB" {
                    [elapsed::<A>(events), elapsed::<B>(events)]
                } else {
                    let b = elapsed::<B>(events);
                    [elapsed::<A>(events), b]
                };
                if i >= warmups {
                    for (values, ns) in times.iter_mut().zip(pair) {
                        values.push(ns);
                    }
                }
            }
            for (mode, mut values) in ["A", "B"].into_iter().zip(times) {
                values.sort_unstable();
                let n = events.len();
                let ns = |index: usize| values[index] as f64 / n as f64;
                let p50 = ns(samples / 2);
                let p95 = ns((samples * 95).div_ceil(100) - 1);
                println!("{round}\t{order}\t{lang}\t{case}\t{n}\t{mode}\t{samples}\t{p50:.3}\t{p95:.3}");
            }
        }
    }
}

fn main() {
    let bench = std::env::args().any(|arg| arg == "--bench");
    // Exercise the current UI path during cargo test --all-targets too.
    if !bench || std::env::args().any(|arg| arg == "--fifth") {
        run::<THIRD, FIFTH>(bench);
    } else if std::env::args().any(|arg| arg == "--fourth") {
        run::<THIRD, FOURTH>(bench);
    } else {
        run::<ORIGINAL, THIRD>(bench);
    }
}

fn run<const A: u8, const B: u8>(bench: bool) {
    const N: usize = 192;
    let key = Some("⌥⇧4".parse().unwrap());
    let custom = Some("cmd+shift+8".parse().unwrap());
    println!("round\torder\tlang\tcase\tevents\tmode\tsamples\tp50_ns\tp95_ns");
    for lang in Language::ALL {
        let ready = Event { open: true, step: Step::Ready, lang, key };
        let intro = Event { step: Step::Intro, ..ready };
        let refresh = Event { open: false, ..ready };
        measure::<A, B>("intro", lang.tag(), &[intro; N], bench);
        measure::<A, B>("ready", lang.tag(), &[ready; N], bench);
        if B == FIFTH {
            measure::<A, B>("custom", lang.tag(), &[Event { key: custom, ..ready }; N], bench);
        }
        if B >= FOURTH {
            measure::<A, B>("unbound", lang.tag(), &[Event { key: None, ..ready }; N], bench);
        }

        // Deny, recheck, grant, revoke. Each group starts with a fresh guide.
        let steps = [Step::Intro, Step::Requesting, Step::Settings, Step::Settings, Step::Granted, Step::Settings];
        let flow: [Event; N] =
            std::array::from_fn(|i| Event { open: i % steps.len() == 0, step: steps[i % steps.len()], ..intro });
        measure::<A, B>("access", lang.tag(), &flow, bench);
        let edits: [Event; N] = std::array::from_fn(|i| Event { key: [key, custom, None][i % 3], ..refresh });
        measure::<A, B>("shortcut", lang.tag(), &edits, bench);
        measure::<A, B>("steady", lang.tag(), &[refresh; N], bench);
    }
    let languages: [Event; N] = std::array::from_fn(|i| Event {
        open: false,
        step: Step::Ready,
        lang: Language::ALL[i % Language::ALL.len()],
        key,
    });
    measure::<A, B>("switch", "all", &languages, bench);
}
