#!/usr/bin/env bash
# Build the same short probe for either revision without exposing the private encoder.
# bash scripts/bench_share_id.sh crates/lumora-core/src/share.rs target/id-bench
set -euo pipefail
{
  printf '%s\n' 'struct ShareId(String);' 'impl ShareId {'
  sed -n '/^    fn from_bytes(bytes: \[u8; 16\]) -> Self {$/,/^    }$/p' "$1"
  cat <<'RS'
}

use std::{hint::black_box, time::Instant};

fn batch(inputs: &[[u8; 16]]) {
    for &bytes in inputs {
        drop(black_box(ShareId::from_bytes(black_box(bytes))));
    }
}

fn main() {
    // Deterministic synthetic bytes, generated outside the timed batches.
    let mut state = 1u32;
    let mut inputs: Vec<[u8; 16]> = (0..4096).map(|_| std::array::from_fn(|_| {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 24) as u8
    })).collect();
    println!("method\twarmup\tsamples\tp50_ns\tp95_ns");
    for method in ["mixed_bytes", "leading_zero"] {
        if method == "leading_zero" {
            for bytes in &mut inputs {
                bytes[0] = 0;
            }
        }
        for &bytes in &inputs {
            assert!(ShareId::from_bytes(bytes).0 == format!("{:032x}", u128::from_be_bytes(bytes)));
        }
        batch(&inputs);
        let mut samples = [0; 9];
        for ns in &mut samples {
            let start = Instant::now();
            batch(&inputs);
            *ns = start.elapsed().as_nanos();
        }
        samples.sort_unstable();
        println!("{method}\t1\t9\t{}\t{}", samples[4], samples[8]);
    }
}
RS
} | rustc --edition=2021 -C opt-level=3 -C lto=thin -C codegen-units=1 -o "$2" -
