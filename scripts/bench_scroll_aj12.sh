#!/usr/bin/env bash
# AJ12 through AJ15 short stitch comparisons. Run from the project root on Linux.
set -euo pipefail
core=crates/lumora-core/src
bench=crates/lumora-capture/benches/scroll_memory.rs
cpu=${CPU:-1}
rounds=(1 2)
pairs=(AB BA)
case ${1:-} in
  ''|--stitch-12) pass=12; base=055bb1e; cases=8 ;;
  --stitch-13|--stitch-13-recheck)
    pass=13; base=f45e23b; cases=10
    if [[ $1 == --stitch-13-recheck ]]; then
      rounds=(2 1)
      pairs=(BA AB)
    fi ;;
  --stitch-14|--stitch-14-recheck)
    pass=14; base=b3b0222; cases=10
    if [[ $1 == --stitch-14-recheck ]]; then
      rounds=(2 1)
      pairs=(BA AB)
    fi ;;
  --stitch-15|--stitch-15-recheck)
    pass=15; base=04299019bc49; cases=11
    if [[ $1 == --stitch-15-recheck ]]; then
      rounds=(2 1)
      pairs=(BA AB)
    fi ;;
  *) echo "Usage · 用法 · 使用方式  $0 [--stitch-12|--stitch-13|--stitch-13-recheck|--stitch-14|--stitch-14-recheck|--stitch-15|--stitch-15-recheck]" >&2; exit 2 ;;
esac
mkdir -p target
d=$(mktemp -d "target/scroll-aj$pass.XXXXXX")
echo "$d"
git show "$base:$core/scroll_capture.rs" > "$d/base.rs"
if [[ $pass == 12 ]]; then
  git show "1475473:$core/scroll_capture.rs" > "$d/after.rs"
  git show "1475473:$bench" > "$d/scroll_memory.rs"
elif [[ $pass == 15 ]]; then
  cp "$core/scroll_capture.rs" "$d/after.rs"
  cp "$bench" "$d/scroll_memory.rs"
else
  # Keep the AJ13 and AJ14 comparisons on their pre-AJ15 inputs.
  git show "04299019bc49:$core/scroll_capture.rs" > "$d/after.rs"
  git show "04299019bc49:$bench" > "$d/scroll_memory.rs"
  if [[ $pass == 14 ]]; then
    patch -s -F 0 "$d/after.rs" < docs/performance-scroll-stitch-14.patch >&2
  fi
fi
flags=(--edition 2021 -D warnings -C codegen-units=1 -O --remap-path-prefix "$d=target/scroll-aj$pass")
for v in base after; do
  printf '#[path = "%s"] pub mod %s;\n' "../../$core/geometry.rs" geometry "../../$core/scroll_trigger.rs" scroll_trigger "$v.rs" scroll_capture > "$d/lib-$v.rs"
  taskset -c "$cpu" rustc "${flags[@]}" --crate-name lumora_core --crate-type rlib "$d/lib-$v.rs" -o "$d/lib$v.rlib"
  taskset -c "$cpu" rustc "${flags[@]}" --extern lumora_core="$d/lib$v.rlib" "$d/scroll_memory.rs" -o "$d/$v"
done
taskset -c "$cpu" rustc "${flags[@]}" --test "$d/lib-after.rs" -o "$d/test"
taskset -c "$cpu" "$d/test" --quiet --test-threads=1

printf 'round\tpair\tversion\tcase\tpeak_bytes\tns_1\tns_2\tns_3\tns_4\tns_5\n' > "$d/results.tsv"
for round in "${rounds[@]}"; do
  args=("--stitch-$pass")
  if [[ $round == 2 ]]; then args+=(--reverse); fi
  for pair in "${pairs[@]}"; do
    order=(base after)
    if [[ $pair == BA ]]; then order=(after base); fi
    for v in "${order[@]}"; do
      log="$d/$round-$pair-$v.tsv"
      taskset -c "$cpu" "$d/$v" "${args[@]}" > "$log"
      awk -v k="$round\t$pair\t$v" '{print k "\t" $0}' "$log" >> "$d/results.tsv"
    done
  done
done
test "$(wc -l < "$d/results.tsv")" -eq $((8 * cases + 1))
python3 - "$d/results.tsv" "$cases" <<'PY'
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

assert len(cases) == int(sys.argv[2])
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
