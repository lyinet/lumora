#!/usr/bin/env bash
# Run from the project root on Linux with the Rust dependencies cached.
set -euo pipefail
base=6afdb0b
pairs=4
case "$*" in
  --smoke) pairs=1 ;;
  "") ;;
  *) echo "Usage · 使用方法 · 使用方式  bash scripts/bench_share_az11.sh [--smoke]" >&2; exit 2 ;;
esac

mkdir -p target
d=$(mktemp -d target/share-az11.XXXXXX)
echo "$d"
mkdir "$d/tmp"
export TMPDIR="$PWD/$d/tmp" CARGO_TARGET_DIR="$PWD/$d/build"
export CARGO_BUILD_JOBS=1 RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
taskset -pc "${CPU:-1}" $$ >/dev/null

# Freeze the driver, store and file helpers across both builds.
pkg=crates/lumora-core
git archive "$base:$pkg" benches/share_upload.rs src/share.rs src/share/{local,policy_tests,upload,upload_tests}.rs |
  tar -xm -C "$d"
git show "$base:$pkg/src/lumora_doc.rs" | sed -n '
  /^use std::path::{Path, PathBuf};$/p
  /^pub fn temp_path_for(/,/^}/p
  /^pub fn write_atomic(/,/^}/p
  /^pub fn write_atomic_with(/,/^}/p
  /^pub(crate) fn replace_file_with(/,/^}/p' > "$d/src/lumora_doc.rs"
printf 'pub mod share;\nmod lumora_doc;\n' > "$d/src/lib.rs"
cat > "$d/Cargo.toml" <<'TOML'
[workspace]
[package]
name = "lumora-core"
version = "0.7.0"
edition = "2021"
rust-version = "1.80"
[dependencies]
serde = {version = "=1.0.229", features = ["derive"]}
serde_json = {version = "=1.0.154", features = ["float_roundtrip"]}
thiserror = "=2.0.21"
libc = "=0.2.191"
[profile.release]
lto = "thin"
codegen-units = 1
strip = "symbols"
panic = "abort"
[[bench]]
name = "share_upload"
harness = false
TOML
cargo generate-lockfile --offline --manifest-path "$d/Cargo.toml"
build_variant() {
  local v=$1
  cargo bench --frozen -j 1 --manifest-path "$d/Cargo.toml" --bench share_upload --no-run
  cp "$(find "$d/build/release/deps" -type f -name 'share_upload-*' -executable -print -quit)" "$d/$v"
  if [[ $v != base ]] && cmp -s "$d/base" "$d/$v"; then exit 1; fi
}

# Within each pass alternate AB and BA. Swap which mode goes first
# for the second block so each version runs at every position.
run_series() {
  local dir=$1 candidate=$2 series=$3 reverse=$4 pair mode flag pos v
  local -a order
  shift 4
  for ((pair=1; pair<=pairs; ++pair)); do
    order=(base "$candidate")
    if ((pair % 2 == reverse)); then
      order=("$candidate" base)
    fi
    for mode in "$@"; do
      flag=--parts-short
      if [[ $mode == reuse ]]; then flag=--parts-reuse-short; fi
      for pos in 0 1; do
        v=${order[pos]}
        "$d/$v" "$flag" | tee "$dir/$series-$pair-$mode-$v.log" |
          awk -v s="$series" -v p="$pair" -v i="$((pos+1))" -v m="$mode" -v v="$v" '
            BEGIN { FS=OFS="\t"; n=split("clean middle tail twice exhausted boundary small",names," ") }
            NR==1 { if ($0!="metric\tsamples\tp50_ms\tp95_ms") exit 1; next }
            {
              if (NF!=4 || $1!=("upload_" names[NR-1]) || $2!=9) exit 1
              if ($3!~/^[0-9]+[.][0-9]+$/ || $4!~/^[0-9]+[.][0-9]+$/ || $3<=0 || $4<$3) exit 1
              print s,p,i,m,v,$0
            }
            END { if (NR!=n+1) exit 1 }' >> "$dir/results.tsv"
      done
    done
  done
}
compare() {
  local dir=$1 candidate=$2 series_count=1
  mkdir -p "$dir"
  printf 'series\tpair\torder\tmode\tversion\tmetric\tsamples\tp50_ms\tp95_ms\n' > "$dir/results.tsv"
  run_series "$dir" "$candidate" first 0 fresh reuse
  if ((pairs > 1)); then
    series_count=2
    if [[ $candidate == aligned ]]; then
      series_count=4
      run_series "$dir" "$candidate" reverse 1 fresh reuse
      run_series "$dir" "$candidate" reuse_first 0 reuse fresh
    fi
    run_series "$dir" "$candidate" reuse_reverse 1 reuse fresh
  fi
  test "$(wc -l < "$dir/results.tsv")" -eq $((1 + 28 * pairs * series_count))
  echo "$dir/results.tsv"
}

# Only the isolated copy changes. Keep the same base binary for both comparisons.
upload="$d/src/share/upload.rs"
cp "$upload" "$d/base.rs"
build_variant base
sed 's/const ALIGN: usize = 64;/const ALIGN: usize = 4096;/' "$d/base.rs" > "$upload"
build_variant aligned
compare "$d" aligned

# Check whether the effect survives when only caller-owned buffers change.
sed '
  /Keep the single-use allocation/i\
    // Use 4 KiB alignment for batches, which amortize the extra padding.\
    // Single-use uploads keep the smaller cache-line allowance.\
    let align = if scratch.is_some() { 4096 } else { 64 };
  /Align the payload for large sequential copies/d
  /const ALIGN: usize = 64;/d
  s/ALIGN/align/g' "$d/base.rs" > "$upload"
build_variant batch
compare "$d/confirm" batch
