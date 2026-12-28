//! cargo bench --locked -j 1 -p lumora-core --bench onboarding_refresh
//! Compare the two guide hints before NSString conversion, without AppKit or TCC.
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

fn replay<const OLD: bool>(events: &[Event], mut emit: impl FnMut(&str, &str)) {
    let mut rendered = None;
    let (mut menu, mut action) = (String::new(), String::new());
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
        if OLD {
            (menu, action) = old_hints(event);
        } else {
            let changes = next.changes_from(previous);
            if changes.fixed_text {
                menu = next.menu_hint();
            }
            if changes.action_hint {
                action = next.action_hint();
            }
        }
        emit(&menu, &action);
    }
}

fn elapsed<const OLD: bool>(events: &[Event]) -> u128 {
    let start = Instant::now();
    replay::<OLD>(black_box(events), |menu, action| {
        black_box((menu, action));
    });
    start.elapsed().as_nanos()
}

fn measure(case: &str, lang: &str, events: &[Event], bench: bool) {
    let mut expected = Vec::new();
    replay::<true>(events, |menu, action| expected.push((menu.to_owned(), action.to_owned())));
    let mut expected = expected.iter();
    replay::<false>(events, |menu, action| {
        let (m, a) = expected.next().unwrap();
        assert_eq!((menu, action), (m.as_str(), a.as_str()));
    });
    assert!(expected.next().is_none());

    let (rounds, warmups, samples) = if bench { (3, 3, 21) } else { (1, 0, 1) };
    for round in 1..=rounds {
        for order in ["AB", "BA"] {
            let mut times = [Vec::with_capacity(samples), Vec::with_capacity(samples)];
            for i in 0..warmups + samples {
                let pair = if order == "AB" {
                    [elapsed::<true>(events), elapsed::<false>(events)]
                } else {
                    let b = elapsed::<false>(events);
                    [elapsed::<true>(events), b]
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
    const N: usize = 192;
    let bench = std::env::args().any(|arg| arg == "--bench");
    let key = Some("⌥⇧4".parse().unwrap());
    let custom = Some("cmd+shift+8".parse().unwrap());
    println!("round\torder\tlang\tcase\tevents\tmode\tsamples\tp50_ns\tp95_ns");
    for lang in Language::ALL {
        let ready = Event { open: true, step: Step::Ready, lang, key };
        let intro = Event { step: Step::Intro, ..ready };
        let refresh = Event { open: false, ..ready };
        measure("intro", lang.tag(), &[intro; N], bench);
        measure("ready", lang.tag(), &[ready; N], bench);

        // Deny, recheck, grant, revoke. Each group starts with a fresh guide.
        let steps = [Step::Intro, Step::Requesting, Step::Settings, Step::Settings, Step::Granted, Step::Settings];
        let flow: [Event; N] =
            std::array::from_fn(|i| Event { open: i % steps.len() == 0, step: steps[i % steps.len()], ..intro });
        measure("access", lang.tag(), &flow, bench);
        let edits: [Event; N] = std::array::from_fn(|i| Event { key: [key, custom, None][i % 3], ..refresh });
        measure("shortcut", lang.tag(), &edits, bench);
        measure("steady", lang.tag(), &[refresh; N], bench);
    }
    let languages: [Event; N] = std::array::from_fn(|i| Event {
        open: false,
        step: Step::Ready,
        lang: Language::ALL[i % Language::ALL.len()],
        key,
    });
    measure("switch", "all", &languages, bench);
}
