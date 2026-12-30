#!/usr/bin/env bash
# AJ12 short stitch comparison. Run from the project root on Linux.
set -euo pipefail
mkdir -p target
d=$(mktemp -d target/scroll-aj12.XXXXXX)
echo "$d"
core=crates/lumora-core/src
bench=crates/lumora-capture/benches/scroll_memory.rs
cpu=${CPU:-1}
git show "055bb1e:$core/scroll_capture.rs" > "$d/base.rs"
cp "$core/scroll_capture.rs" "$d/after.rs"
flags=(--edition 2021 -D warnings -C codegen-units=1 -O --remap-path-prefix "$d=target/scroll-aj12")
for v in base after; do
  printf '#[path = "%s"] pub mod %s;\n' "../../$core/geometry.rs" geometry "../../$core/scroll_trigger.rs" scroll_trigger "$v.rs" scroll_capture > "$d/lib-$v.rs"
  taskset -c "$cpu" rustc "${flags[@]}" --crate-name lumora_core --crate-type rlib "$d/lib-$v.rs" -o "$d/lib$v.rlib"
  taskset -c "$cpu" rustc "${flags[@]}" --extern lumora_core="$d/lib$v.rlib" "$bench" -o "$d/$v"
done
taskset -c "$cpu" rustc "${flags[@]}" --test "$d/lib-after.rs" -o "$d/test"
taskset -c "$cpu" "$d/test" --quiet --test-threads=1

printf 'round\tpair\tversion\tcase\tpeak_bytes\tns_1\tns_2\tns_3\tns_4\tns_5\n' > "$d/results.tsv"
for round in 1 2; do
  args=(--stitch-12)
  if [[ $round == 2 ]]; then args+=(--reverse); fi
  for pair in AB BA; do
    order=(base after)
    if [[ $pair == BA ]]; then order=(after base); fi
    for v in "${order[@]}"; do
      log="$d/$round-$pair-$v.tsv"
      taskset -c "$cpu" "$d/$v" "${args[@]}" > "$log"
      awk -v k="$round\t$pair\t$v" '{print k "\t" $0}' "$log" >> "$d/results.tsv"
    done
  done
done
test "$(wc -l < "$d/results.tsv")" -eq 65
python3 - "$d/results.tsv" <<'PY'
import csv
import sys
from statistics import median

cases = {}
with open(sys.argv[1]) as f:
    for row in csv.DictReader(f, delimiter='\t'):
        key = row['round'], row['pair'], row['version']
        values = [int(row[f'ns_{i}']) for i in range(1, 6)]
        results = cases.setdefault(row['case'], {})
        assert key not in results and min(values) > 0
        results[key] = median(values), max(values), int(row['peak_bytes'])

assert len(cases) == 8
for name, rows in cases.items():
    def series(version, index):
        return [rows[r, p, version][index] for r in '12' for p in ('AB', 'BA')]
    a, b = (series(v, 0) for v in ('base', 'after'))
    ta, tb = (median(series(v, 1)) for v in ('base', 'after'))
    peaks = {r[2] for r in rows.values()}
    assert len(peaks) == 1
    change = 100 * (median(b) / median(a) - 1)
    wins = sum(y < x for x, y in zip(a, b))
    print(f'| `{name}` | {median(a)/1e6:.3f} → {median(b)/1e6:.3f} | {change:+.2f}% | {wins}/4 | '
          f'{ta/1e6:.3f} → {tb/1e6:.3f} | {peaks.pop():,} |')
PY
