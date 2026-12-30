#!/usr/bin/env bash
# BF12 selection microbenchmark. BF13 and BF14 use the same short workload.
# Run from the checkout root on one CPU.
# The two libraries differ only in export.rs, export/copy.rs and history.rs.
set -euo pipefail
case "${1:-}" in
  "") pass=12; base=fb17dbb; modes=(report focus) ;;
  --bf13) pass=13; base=3c67f8ce6245; modes=(report) ;;
  --bf14) pass=14; base=e4d4e13ce620; modes=(report) ;;
  *) echo "Usage: $0 [--bf13|--bf14]" >&2; exit 2 ;;
esac
workload=$pass
if [[ $pass == 14 ]]; then workload=13; fi
mkdir -p target
d=$(mktemp -d "target/export-bf$pass.XXXXXXXX")
printf '%s\n' "$d"
export TMPDIR="$PWD/$d" CARGO_PKG_VERSION=0.7.0
src=$PWD/crates/lumora-core/src
if [[ -z ${DEPS:-} ]]; then
  # Build just the dependencies of the isolated modules.
  mkdir -p "$d/deps/src"
  touch "$d/deps/src/lib.rs"
  cat > "$d/deps/Cargo.toml" <<'TOML'
[workspace]
[package]
name = "export-bench-deps"
version = "0.0.0"
edition = "2021"
[dependencies]
libc = "=0.2.191"
serde = { version = "=1.0.229", features = ["derive"] }
serde_json = { version = "=1.0.154", features = ["float_roundtrip"] }
thiserror = "=2.0.21"
TOML
  cargo build -j 1 --manifest-path "$d/deps/Cargo.toml" --target-dir "$d/deps/target"
  DEPS="$d/deps/target/debug/deps"
fi
deps=$DEPS
flags=(--edition=2021 -O -Ccodegen-units=1 -Dwarnings -Ldependency="$deps")
for lib in libc serde serde_json thiserror; do
  libs=("$deps/lib$lib-"*.rlib)
  [[ ${#libs[@]} == 1 && -f ${libs[0]} ]] || { echo "Expected one $lib rlib in $deps" >&2; exit 1; }
  flags+=(--extern "$lib=${libs[0]}")
done
for v in base work; do
  out="$d/$v"
  mkdir -p "$out/export"
  for mod in annotate color.rs geometry.rs selection.rs snap.rs lumora_doc.rs filename.rs click_log.rs history format.rs i18n.rs beautify.rs; do
    ln -sfn "$src/$mod" "$out/$mod"
  done
  for mod in export.rs export/copy.rs history.rs; do
    if [[ $v == base ]]; then
      git show "$base:crates/lumora-core/src/$mod" > "$out/$mod"
    else
      cp "$src/$mod" "$out/$mod"
    fi
  done
  {
    printf 'pub mod %s;\n' annotate color geometry selection snap i18n lumora_doc beautify filename click_log history export format
    echo 'pub use geometry::{Point, Rect, Size};'
    echo 'pub mod transcript { use std::path::{Path, PathBuf};'
    sed -n '/^pub fn sidecar_path(/,/^}/p' "$src/transcript/mod.rs"
    echo '} pub mod tutorial { use std::path::{Path, PathBuf};'
    sed -n '/^fn stem_of(/,/^}/p; /^pub fn sidecar_path(/,/^}/p; /^pub fn image_dir(/,/^}/p' "$src/tutorial/mod.rs"
    echo '}'
  } > "$out/lib.rs"
  rustc "${flags[@]}" --crate-name lumora_core --crate-type=rlib "$out/lib.rs" -o "$out/liblumora_core.rlib"
done

# Also run a smaller set with the same libraries to check gains and regressions.
driver=crates/lumora-core/benches/export_queue.rs
if [[ $pass == 12 ]]; then
  sed '/^    if reverse {/i\    cases.retain(|c| matches!(c.0, "groups_half" | "crowded_half" | "groups_all" | "crowded_all" | "groups_alias" | "groups_width" | "groups_collision" | "groups_quarter" | "except_first" | "middle_gap" | "late_gap" | "mixed_all" | "mixed_except_first" | "unique_all" | "daily_all" | "alias_all"));' "$driver" > "$d/focus.rs"
fi
run_pairs() {
  local mode=$1 out=$2 pair=0 dir order v args variants
  printf 'pair\torder\tdirection\tvariant\tround\tmetric\tselected\tsamples\tp50_us\tp95_us\n' > "$out"
  for dir in forward reverse; do
    args=("--queue-$workload")
    if [[ $dir == reverse ]]; then args+=(--reverse); fi
    for order in AB BA; do
      ((++pair))
      variants=(base work)
      if [[ $order == BA ]]; then variants=(work base); fi
      for v in "${variants[@]}"; do
        "$d/$v/$mode" "${args[@]}" |
          awk -v prefix="$pair\t$order\t$dir\t$v" 'NR>1 {print prefix "\t" $0}' >> "$out"
      done
    done
  done
  wc -l "$out"
}
for mode in "${modes[@]}"; do
  if [[ $mode == focus ]]; then driver="$d/focus.rs"; fi
  for v in base work; do
    rustc "${flags[@]}" --extern lumora_core="$d/$v/liblumora_core.rlib" "$driver" -o "$d/$v/$mode"
  done
  run_pairs "$mode" "$d/$mode.tsv"
  if [[ $pass == 14 ]]; then run_pairs "$mode" "$d/recheck.tsv"; fi
done
