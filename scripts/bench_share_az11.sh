#!/usr/bin/env bash
# Run from the project root on Linux with the Rust dependencies cached.
set -euo pipefail
base=6afdb0b
pairs=4
round=az11
portable=0
reads=0
resize=0
metrics="clean middle tail twice exhausted boundary small"
if [[ ${1:-} == --az12 || ${1:-} == --az13 || ${1:-} == --az15 ]]; then
  round=${1#--}
  if [[ $round == az15 ]]; then
    base=0a65c2076840
    pairs=2
    resize=1
    resize_flag=--parts-resize-after-first
    metrics="clean middle tail twice exhausted shrink_after_first grow_after_first boundary small"
  elif [[ $round == az13 ]]; then
    base=8948891
    resize=1
    resize_flag=--parts-resize
    metrics="clean middle tail twice exhausted shrink grow boundary small"
  else
    base=f2fcd5e
    az12_work=c40a6bc
    pairs=6
  fi
  shift
  if [[ ${1:-} == --portable ]]; then
    portable=1
    round+=-portable
    shift
  fi
  if [[ ${1:-} == --reads ]]; then reads=1; shift; fi
fi
if (( !reads )) && [[ ${1:-} == --smoke ]]; then pairs=1; shift; fi
if (( $# )); then
  echo "Usage · 使用方法 · 使用方式  bash scripts/bench_share_az11.sh { [--smoke] | { --az12 | --az13 | --az15 } [--portable] [--smoke | --reads] }" >&2
  exit 2
fi

mkdir -p target
d=$(mktemp -d "target/share-$round.XXXXXX")
echo "$d"
mkdir "$d/tmp"
export TMPDIR="$PWD/$d/tmp" CARGO_TARGET_DIR="$PWD/$d/build"
export CARGO_BUILD_JOBS=1 RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
taskset -pc "${CPU:-1}" $$ >/dev/null

# Freeze the driver, store and file helpers across both builds.
pkg=crates/lumora-core
git archive "$base:$pkg" benches/share_upload.rs src/share.rs src/share/{local,policy_tests,upload,upload_tests}.rs |
  tar -xm -C "$d"
if [[ $round == az13* ]]; then
  cp "$pkg/benches/share_upload.rs" "$d/benches/"
elif ((reads && !resize)); then
  git show "$az12_work:$pkg/benches/share_upload.rs" > "$d/benches/share_upload.rs"
fi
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

run_driver() {
  local v=$1
  local -a args=("$2")
  if ((resize)); then
    args+=("$resize_flag")
    if [[ $v == base ]]; then args+=(--expect-late-abort); fi
  fi
  "$d/$v" "${args[@]}"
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
        run_driver "$v" "$flag" | tee "$dir/$series-$pair-$mode-$v.log" |
          awk -v s="$series" -v p="$pair" -v i="$((pos+1))" -v m="$mode" -v v="$v" -v metrics="$metrics" '
            BEGIN { FS=OFS="\t"; n=split(metrics,names," ") }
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
  local -a cases
  read -r -a cases <<< "$metrics"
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
    if [[ $candidate == work ]]; then
      # Repeat both blocks with the order of the builds reversed.
      series_count=4
      run_series "$dir" "$candidate" reverse 1 fresh reuse
      run_series "$dir" "$candidate" reuse_first 0 reuse fresh
    fi
  fi
  test "$(wc -l < "$dir/results.tsv")" -eq $((1 + 4 * ${#cases[@]} * pairs * series_count))
  echo "$dir/results.tsv"
}

# Only the isolated copy changes. Keep the same base binary for both comparisons.
upload="$d/src/share/upload.rs"
cp "$upload" "$d/base.rs"
if [[ $round != az11 ]]; then
  # Compare just upload.rs. Optionally exercise the bounded read_to_end
  # fallback on Linux in both builds, leaving other platform choices intact.
  if [[ $round == az15* ]]; then
    # Reproduce the withdrawn change only in the isolated copy. Both builds
    # use the patched driver, differing only in the upload implementation.
    git apply -p3 --directory="$d" docs/performance-share-upload-15.patch
    cp "$upload" "$d/work.rs"
  elif ((resize)); then
    cp "$pkg/src/share/upload.rs" "$d/work.rs"
  else
    # The AZ12 parent module predates the shared read_into_spare helper.
    git show "$az12_work:$pkg/src/share/upload.rs" > "$d/work.rs"
  fi
  for v in base work; do
    if ((portable)); then
      # The cfg attributes moved inside read_first_part after AZ12.
      sed -e 's/^\([[:blank:]]*\)#\[cfg(unix)\]$/\1#[cfg(any())]/' \
          -e '/^[[:blank:]]*#\[cfg(not(unix))\]$/d' "$d/$v.rs" > "$upload"
      grep -q 'file.take(len as u64).read_to_end(buffer)' "$upload"
      if grep -q '#\[cfg(unix)\]' "$upload"; then exit 1; fi
    else
      cp "$d/$v.rs" "$upload"
    fi
    build_variant "$v"
  done
  if ((!reads)); then compare "$d" work; fi
  # Record calls and bytes from the same binaries, outside timing.
  if ((reads || resize)); then
    header=$'mode\tmetric\tsample\tsyscr'
    if ((resize)); then header+=$'\tputs\tsent_bytes'; fi
    printf 'version\t%s\n' "$header" > "$d/reads.tsv"
    for v in base work; do
      run_driver "$v" --parts-reads | awk -v v="$v" -v metrics="$metrics" -v header="$header" '
        BEGIN { FS=OFS="\t"; n=split(metrics,names," "); cols=split(header,fields,"\t") }
        NR==1 { if ($0!=header) exit 1; next }
        {
          i=NR-2
          if (NF!=cols || $1!=(i%20<10?"fresh":"reuse") || $2!=("upload_" names[int(i/20)+1])) exit 1
          if ($3!=i%10 || $4!~/^[1-9][0-9]*$/) exit 1
          if (cols==6 && ($5!~/^[0-9]+$/ || $6!~/^[0-9]+$/)) exit 1
          print v,$0
        }
        END { if (NR!=1+n*20) exit 1 }' >> "$d/reads.tsv"
    done
    echo "$d/reads.tsv"
  fi
  exit 0
fi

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
