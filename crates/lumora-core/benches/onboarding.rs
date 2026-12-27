//! Cost of formatting the two dynamic hints on guide refresh. No AppKit,
//! TCC calls, timers, sleep, or user settings are involved.
use std::hint::black_box;
use std::time::Instant;

use lumora_core::i18n::Language;
use lumora_core::onboarding::{Presentation, Step};

const EVENTS: usize = 256;
const SAMPLES: usize = 7;

fn replay(inputs: &[Presentation], only_changes: bool) -> usize {
    let mut rendered = None;
    let mut hints = None;
    let mut updates = 0;
    for &input in inputs {
        let next = black_box(input);
        if !only_changes || rendered.replace(next) != Some(next) {
            hints = Some((next.menu_hint(), next.action_hint()));
            updates += 1;
        }
        black_box(&hints);
    }
    updates
}

fn run(case: &str, inputs: &[Presentation], changes: usize) {
    for pair in 1..=3 {
        let mut times = [[0_u128; SAMPLES]; 2];
        for sample in 0..=SAMPLES {
            for changed in [pair % 2 == 0, pair % 2 != 0] {
                let start = Instant::now();
                let updates = replay(inputs, changed);
                let elapsed = start.elapsed().as_nanos();
                assert_eq!(updates, if changed { changes } else { EVENTS });
                if sample != 0 {
                    times[usize::from(changed)][sample - 1] = elapsed;
                }
            }
        }
        for (strategy, mut samples) in ["always", "changed"].into_iter().zip(times) {
            samples.sort_unstable();
            let ns = |i: usize| samples[i] as f64 / EVENTS as f64;
            let updates = if strategy == "always" { EVENTS } else { changes };
            println!(
                "{case}\t{pair}\t{strategy}\t{EVENTS}\t{updates}\t{SAMPLES}\t{:.3}\t{:.3}",
                ns(SAMPLES / 2),
                ns(SAMPLES - 1)
            );
        }
    }
}

fn main() {
    let key = Some("cmd+shift+8".parse().unwrap());
    let ready = |lang| Presentation::new(Step::Ready, lang, key);
    println!("case\tpair\tstrategy\tevents\tupdates\tsamples\tp50_ns\tp95_ns");
    run("intro", &[Presentation::new(Step::Intro, Language::En, None); EVENTS], 1);
    run("ready", &[ready(Language::En); EVENTS], 1);
    // Include language changes and the worst case where every event redraws.
    for (case, period) in [("mixed", 8), ("switch", 1)] {
        let inputs: Vec<_> = (0..EVENTS).map(|i| ready(Language::ALL[(i / period) % 3])).collect();
        run(case, &inputs, EVENTS / period);
    }
}
