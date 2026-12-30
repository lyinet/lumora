#!/usr/bin/env bash
# Reproduce the X11R through X15R short runs from the repository root on Linux.
set -euo pipefail
round=x11r
base=7ecb1db
pairs=11
if [[ ${1:-} == --x12 ]]; then
  round=x12r
  base=1475473
  pairs=12
  shift
elif [[ ${1:-} == --x13 ]]; then
  round=x13r
  base=c72489b
  pairs=13
  shift
elif [[ ${1:-} == --x14 ]]; then
  round=x14r
  base=e2812dd
  pairs=14
  shift
elif [[ ${1:-} == --x15 ]]; then
  round=x15r
  base=95f0d005c782
  pairs=15
  shift
fi
case "$*" in
  --smoke) pairs=1 ;;
  "") ;;
  *) echo "Usage · 使用方法 · 使用方式  bash scripts/bench_editor_x11r.sh [--x12|--x13|--x14|--x15] [--smoke]" >&2; exit 2 ;;
esac

core=crates/lumora-core/src
mkdir -p target
d=$(mktemp -d "target/editor-$round.XXXXXX")
echo "$d"
mkdir -p "$d"/{tmp,benches,src/editor}
export TMPDIR="$PWD/$d/tmp" CARGO_TARGET_DIR="$PWD/$d/build"
export CARGO_BUILD_JOBS=1 RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
taskset -pc "${CPU:-1}" $$ >/dev/null

# Match X10R's release settings and avoid the AppKit-only workspace.
cat > "$d/Cargo.toml" <<'TOML'
[workspace]
[package]
name = "lumora-core"
version = "0.7.0"
edition = "2021"
rust-version = "1.80"
[dependencies]
serde = {version = "=1.0.229", features = ["derive"]}
[profile.release]
lto = "thin"
codegen-units = 1
strip = "symbols"
panic = "abort"
[lib]
path = "lib.rs"
[[bench]]
name = "editor"
harness = false
TOML
cat > "$d/lib.rs" <<'RS'
pub mod geometry;
pub mod selection;
pub mod color;
pub mod snap;
pub mod annotate;
pub use geometry::{Point, Rect, Size};
RS
git archive "$base:$core" {geometry,selection,color,snap}.rs annotate/{mod,document,editor,path,render,shape,style}.rs | tar -xm -C "$d"
git show "$base:crates/lumora-ui/src/editor/layers.rs" > "$d/src/editor/layers.rs"
if [[ $round == x13r ]]; then
  # Keep the pre-X15R growth driver for the historical comparison.
  git show 95f0d005c782:crates/lumora-ui/benches/editor.rs > "$d/benches/editor.rs"
elif [[ $round == x15r ]]; then
  cp crates/lumora-ui/benches/editor.rs "$d/benches/"
else
  git show "$base:crates/lumora-ui/benches/editor.rs" > "$d/benches/editor.rs"
fi
cargo generate-lockfile --offline --manifest-path "$d/Cargo.toml"
for version in base work; do
  if [[ $version == work ]]; then
    if [[ $round == x15r ]]; then
      # The X15R candidate was withdrawn. Apply it only to the isolated copy.
      patch --batch --forward --fuzz=0 "$d/annotate/editor.rs" < docs/performance-editor-stroke-review-15.patch
    elif [[ $round == x14r ]]; then
      # The X14R candidate was withdrawn. Apply it only to the isolated copy.
      patch --batch --forward --fuzz=0 "$d/annotate/editor.rs" < docs/performance-editor-stroke-review-14.patch
    elif [[ $round == x12r || $round == x13r ]]; then
      cp crates/lumora-ui/src/editor/layers.rs "$d/src/editor/"
    else
      cp "$core"/annotate/{document,editor}.rs "$d/annotate/"
    fi
  fi
  cargo bench --manifest-path "$d/Cargo.toml" --frozen -j 1 --bench editor --no-run
  cp "$(find "$d/build/release/deps" -type f -name 'editor-*' -executable -print -quit)" "$d/$version"
done

run_pairs() {
  local dir=$1 reverse=$2 flag rows pair version
  local -a order
  local out="$dir/results.tsv"
  mkdir -p "$dir"
  printf 'flag\tpair\tversion\tmetric\tsamples\tp50_ms\tp95_ms\n' > "$out"
  local growth=24 snap=0
  local -a flags=(--layer-stroke-live --layer-stroke --layer-stroke-growth)
  if [[ $round == x13r || $round == x14r || $round == x15r ]]; then growth=30; fi
  if [[ $round == x15r ]]; then
    flags+=(--layer-stroke-snap)
    snap=2
  fi
  for flag in "${flags[@]}"; do
    rows=8
    if [[ $flag == --layer-stroke-growth ]]; then rows=$growth; fi
    if [[ $flag == --layer-stroke-snap ]]; then rows=$snap; fi
    for ((pair=1; pair<=pairs; ++pair)); do
      order=(base work)
      if ((pair % 2 == reverse)); then order=(work base); fi
      for version in "${order[@]}"; do
        "$d/$version" "$flag" --short --bench |
          tee "$dir/$flag-$pair-$version.log" |
          awk -v f="$flag" -v p="$pair" -v v="$version" -v n="$rows" '
            BEGIN { OFS="\t" }
            NR > 1 {
              if (NF != 4 || $2 != 9 || $3 <= 0 || $4 < $3 || seen[$1]++) exit 1
              print f,p,v,$0
            }
            END { if (NR != n+1) exit 1 }' >> "$out"
      done
    done
  done
  test "$(wc -l < "$out")" -eq $((1 + 2 * (16 + growth + snap) * pairs))
  echo "$out"
}

# In the repeat, reverse which build runs first for every pair.
run_pairs "$d" 0
if ((pairs > 1)); then run_pairs "$d/repeat" 1; fi
