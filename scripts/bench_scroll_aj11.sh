#!/usr/bin/env bash
# Reproduce the AJ11 tables in docs/performance.md from the project root.
# Linux x86_64, CPU 1. All generated sources and binaries stay under target/.
set -euo pipefail
rounds=4
if [[ ${1:-} == --smoke ]]; then rounds=1; fi
mkdir -p target
d=$(mktemp -d target/scroll-aj11.XXXXXX)
echo "$d"
core=crates/lumora-core/src
bench=crates/lumora-capture/benches/scroll_memory.rs
git show "cd268f9:$core/scroll_capture.rs" > "$d/base.rs"
cp "$core/scroll_capture.rs" "$d/after.rs"
flags=(--edition 2021 -D warnings -C codegen-units=1 -C opt-level=3 --remap-path-prefix "$d=target/scroll-aj11")
for v in base after; do
  printf '#[path = "%s"] pub mod %s;\n' "../../$core/geometry.rs" geometry "../../$core/scroll_trigger.rs" scroll_trigger "$v.rs" scroll_capture > "$d/lib-$v.rs"
  taskset -c 1 rustc "${flags[@]}" --crate-name lumora_core --crate-type rlib "$d/lib-$v.rs" -o "$d/lib$v.rlib"
  taskset -c 1 rustc "${flags[@]}" --extern lumora_core="$d/lib$v.rlib" "$bench" -o "$d/$v"
done
size "$d/base" "$d/after"
taskset -c 1 rustc "${flags[@]}" --test "$d/lib-after.rs" -o "$d/test"
taskset -c 1 "$d/test" --quiet --test-threads=1

# Compare the private signature function without exposing it in the library.
cat > "$d/probe.rs" <<'RS'

pub fn probe() {
    use std::{hint::black_box, time::Instant};
    let mut widths = [1280, 1366, 1919, 1920, 2048, 2049, 2303, 2304, 2559, 2560, 2561];
    if std::env::args().any(|s| s == "--reverse") {
        widths.reverse();
    }
    for width in widths {
        let bytes = (0..width * 800 * 4).map(|i| (i * 73 + i / 7) as u8).collect();
        let frame = Frame::new(width, 800, 4, bytes).unwrap();
        let run = || { black_box(Sig::of(black_box(&frame))); };
        run();
        let ns = std::array::from_fn::<_, 9, _>(|_| {
            let t = Instant::now();
            for _ in 0..4 { run(); }
            t.elapsed().as_nanos() / 4
        });
        let mut sorted = ns;
        sorted.sort_unstable();
        print!("{width}\t{}\t{}", sorted[4], sorted[8]);
        for n in ns { print!("\t{n}"); }
        println!();
    }
}
RS
for v in base after; do
  cat "$d/$v.rs" "$d/probe.rs" > "$d/probe-$v.rs"
  sed "s/\"$v\.rs\"/\"probe-$v.rs\"/" "$d/lib-$v.rs" > "$d/main-$v.rs"
  echo 'fn main() { scroll_capture::probe(); }' >> "$d/main-$v.rs"
  taskset -c 1 rustc "${flags[@]}" "$d/main-$v.rs" -o "$d/sig-$v"
done

# Link both versions in a single process. Share the page and allocator,
# and use the same checked Case::sample implementation for each library.
for v in base after; do
  taskset -c 1 rustc "${flags[@]}" --crate-name "${v}_core" --crate-type rlib "$d/lib-$v.rs" -o "$d/lib${v}_core.rlib"
done
python3 - "$bench" "$d/paired.rs" <<'PY'
from pathlib import Path
import sys
src = Path(sys.argv[1]).read_text()
imports = next(l for l in src.splitlines() if l.startswith('use lumora_core::'))
shared = src[src.index('use std::alloc'):src.index('fn begin_peak')]
shared = shared.replace(imports, '').replace('const DEFAULT_SAMPLES: usize = 9;', '')
case = src[src.index('fn begin_peak'):src.index('    fn report<')]
out = [shared]
for v in ['base', 'after']:
    out += ['mod ' + v + ' { use super::*;', imports.replace('lumora_core', v+'_core'), case, """
    }
    pub fn run(page: &[u8], width: usize) -> (usize, u128) {
        Case { width, height: 800, header: 32, footer: 16, sidebar: 0,
            step: 240, positions: &[0, 1, 2, 3, 4, 5, 6, 7] }.sample(page, true)
    }
}"""]
out.append(r"""
fn main() {
    println!("width\tpair\torder\tpeak_bytes\tbase_ns\tafter_ns");
    for width in [1366, 2560] {
        let data = page(width, 800 + 7*240, 0);
        base::run(&data, width);
        after::run(&data, width);
        for k in 1..=8 {
            let a;
            let b;
            let order;
            if k % 2 == 1 {
                order = "AB";
                a = base::run(&data, width);
                b = after::run(&data, width);
            } else {
                order = "BA";
                b = after::run(&data, width);
                a = base::run(&data, width);
            }
            assert_eq!(a.0, b.0);
            println!("{width}\t{k}\t{order}\t{}\t{}\t{}", a.0, a.1, b.1);
        }
    }
}
""")
Path(sys.argv[2]).write_text('\n'.join(out))
PY
taskset -c 1 rustc "${flags[@]}" --extern base_core="$d/libbase_core.rlib" --extern after_core="$d/libafter_core.rlib" "$d/paired.rs" -o "$d/paired"

# Repeat AB and BA in fresh processes, alternating case order by round.
printf 'round\tpair\tversion\tcase\tsamples\tp50_bytes\tp95_bytes\tp50_ns\tp95_ns\n' > "$d/results.tsv"
printf 'round\tpair\tversion\twidth\tp50_ns\tp95_ns' > "$d/sig.tsv"
printf '\tns_%s' {1..9} >> "$d/sig.tsv"
printf '\n' >> "$d/sig.tsv"
for series in results sig; do
  for ((round=1; round<=rounds; round++)); do
    args=()
    if (( round % 2 == 0 )); then args+=(--reverse); fi
    for pair in AB BA; do
      order=(base after)
      if [[ $pair == BA ]]; then order=(after base); fi
      for v in "${order[@]}"; do
        log="$d/$series-$round-$pair-$v.log"
        if [[ $series == results ]]; then
          taskset -c 1 "$d/$v" --stitch-11 "${args[@]}" > "$log"
          taskset -c 1 "$d/$v" >> "$log"
        else
          taskset -c 1 "$d/sig-$v" "${args[@]}" > "$log"
        fi
        awk -v k="$round\t$pair\t$v" '{print k "\t" $0 (NF==4 ? "\tNA\tNA" : "")}' "$log" >> "$d/$series.tsv"
      done
    done
  done
done
taskset -c 1 "$d/paired" > "$d/paired.tsv"
test "$(wc -l < "$d/results.tsv")" -eq $((1 + 48 * rounds))
test "$(wc -l < "$d/sig.tsv")" -eq $((1 + 44 * rounds))
test "$(wc -l < "$d/paired.tsv")" -eq 17
