#!/usr/bin/env bash
# AU12-scroll, short comparison on Linux. Run from the project root.
set -euo pipefail
mkdir -p target
d=$(mktemp -d target/scroll-au12.XXXXXX)
echo "$d"
core=crates/lumora-core/src
bench=crates/lumora-capture/benches/scroll_memory.rs
cpu=${CPU:-1}
git show "e796d37:$core/scroll_capture.rs" > "$d/base.rs"
case ${1:-} in
  '') cp "$core/scroll_capture.rs" "$d/after.rs" ;;
  --candidate-16)
    # Only vary the transfer limit in the temporary source.
    sed 's/const MAX_CHUNKS: usize = 12;/const MAX_CHUNKS: usize = 16;/' "$core/scroll_capture.rs" > "$d/after.rs"
    grep -q 'const MAX_CHUNKS: usize = 16;' "$d/after.rs" ;;
  *) echo "Usage · 用法 · 使用方式  $0 [--candidate-16]" >&2; exit 2 ;;
esac
flags=(--edition 2021 -D warnings -C codegen-units=1 -O --remap-path-prefix "$d=target/scroll-au12")
for v in base after; do
  printf '#[path = "%s"] pub mod %s;\n' "../../$core/geometry.rs" geometry "../../$core/scroll_trigger.rs" scroll_trigger "$v.rs" scroll_capture > "$d/lib-$v.rs"
  taskset -c "$cpu" rustc "${flags[@]}" --crate-name lumora_core --crate-type rlib "$d/lib-$v.rs" -o "$d/lib$v.rlib"
  taskset -c "$cpu" rustc "${flags[@]}" --extern lumora_core="$d/lib$v.rlib" "$bench" -o "$d/$v"
done
taskset -c "$cpu" rustc "${flags[@]}" --test "$d/lib-after.rs" -o "$d/test"
taskset -c "$cpu" "$d/test" --quiet --test-threads=1

out="$d/au12.tsv"
printf 'order\tgroup\tversion\tcase\tsamples\tp50_bytes\tp95_bytes\tp50_ns\tp95_ns\n' > "$out"
for order in forward reverse; do
  args=(--memory-12)
  if [[ $order == reverse ]]; then args+=(--reverse); fi
  for group in 1 2; do
    versions=(base after)
    if [[ $order-$group == forward-2 || $order-$group == reverse-1 ]]; then versions=(after base); fi
    for v in "${versions[@]}"; do
      log="$d/$order-$group-$v.tsv"
      taskset -c "$cpu" "$d/$v" "${args[@]}" > "$log"
      awk -v k="$order\t$group\t$v" '{print k "\t" $0}' "$log" >> "$out"
    done
  done
done
python3 - "$out" <<'PY'
import csv
import sys
from statistics import median

cases = {}
with open(sys.argv[1]) as f:
    for row in csv.DictReader(f, delimiter='\t'):
        key = row['order'], row['group'], row['version']
        entries = cases.setdefault(row['case'], {})
        assert key not in entries and row['samples'] == '5'
        assert row['p50_bytes'] == row['p95_bytes']
        t = int(row['p50_ns']), int(row['p95_ns'])
        assert 0 < t[0] <= t[1]
        entries[key] = int(row['p50_bytes']), *t

controls = {'mixed', 'both_ends', 'deep_down', 'deep_up'}
long_jumps = {'turn_down', 'turn_up', 'far_down', 'far_up'}
assert set(cases) == controls | long_jumps
for name, entries in cases.items():
    assert len(entries) == 8
    def series(version, metric):
        return [entries[o, g, version][metric] for o in ('forward', 'reverse') for g in ('1', '2')]
    def peak(version):
        values = set(series(version, 0))
        assert len(values) == 1
        return values.pop()
    a, b = peak('base'), peak('after')
    assert b <= a and (name in controls or b < a), (name, a, b)
    p50, p95 = [[median(series(v, i)) / 1e6 for v in ('base', 'after')] for i in (1, 2)]
    wins = sum(y < x for x, y in zip(series('base', 1), series('after', 1)))
    print(f'| `{name}` | {a:,} → {b:,} | {(1-b/a)*100:.2f}% | '
          f'{p50[0]:.3f} → {p50[1]:.3f} | {p95[0]:.3f} → {p95[1]:.3f} | {wins}/4 |')
PY
