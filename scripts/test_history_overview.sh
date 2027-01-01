#!/usr/bin/env bash
# Exercise the production history callbacks without AppKit, a real clock or a pasteboard.
# Pass a freshly built lumora_core rlib and its dependency directory, for example
# bash scripts/test_history_overview.sh target/debug/liblumora_core.rlib target/debug/deps
# No Cargo invocation, network access, AppKit or user data is required.
set -euo pipefail
cd "$(dirname "$0")/.."
core=${1:?usage: test_history_overview.sh path/to/liblumora_core.rlib [dependency-dir]}
deps=${2:-$(dirname "$core")}
out=target/history-overview-test
mkdir -p "$out"
window=crates/lumora-ui/src/history_window.rs
flow=apps/lumora/src/history_flow.rs

# Only the platform boundary is mocked. A renamed or missing method fails compilation.
methods() {
    local file=$1 name
    shift
    for name in "$@"; do
        sed -n "/^    .*fn $name(/,/^    }$/p" "$file"
    done
}
cp scripts/test_history_overview.rs "$out/tests.rs"
{
    sed -n '/^pub struct ThumbRequest {/,/^}/p; /^pub enum HistoryAction {/,/^}/p' crates/lumora-ui/src/events.rs
    sed -n '/^pub const PAGE: usize = /p' "$window"
    echo 'mod history_keys { use super::*;'
    sed -n '/^pub(crate) fn restore(/,/^}$/p' crates/lumora-ui/src/history_keys.rs
    echo '}'
    echo 'impl State {'
    methods "$window" overview_line show_overview item_at restored_index refresh_overview refresh_grid watch_clock rebuild rebuild_at \
        update_time_range rebuild_filtered \
        copy_overview copy_favorite_list ocr_selection_action update_selection_summary update_selection_controls
    echo '}'
    echo 'impl HistoryWindow {'
    methods "$window" relabel set_snapshot
    echo '}'
    echo 'impl History {'
    methods "$flow" close_window selected_ocr_items
    echo '}'
    echo 'impl App {'
    methods apps/lumora/src/app.rs pending_history_copy_or_close
    methods "$flow" relabel_history history_copy_guard history_copy_overview history_copy_favorite_list history_copy_ocr_markdown
    echo '}'
} >> "$out/tests.rs"
rustc --edition=2021 --test -C codegen-units=1 -L "dependency=$deps" --extern "lumora_core=$core" \
    "$out/tests.rs" -o "$out/tests"
"$out/tests" --test-threads=1
