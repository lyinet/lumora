#!/usr/bin/env bash
# Exercise the real editor dispatch, queued saves, version review and restore.
# Only the AppKit controls, images, clock and dispatch queues are simulated.
set -euo pipefail
cd "$(dirname "$0")/.."
core=$1
deps=$2
out=target/annotation-versions-test
mkdir -p "$out"
ui=crates/lumora-ui/src/editor
events=crates/lumora-ui/src/events.rs
doc=apps/lumora/src/doc_flow.rs
editor=apps/lumora/src/editor_flow.rs
grep -q 'Msg::VersionsTitle, ToolbarAction::Versions' "$ui/toolbar.rs"
grep -q 'Msg::ReviewTitle, ToolbarAction::Review' "$ui/toolbar.rs"
grep -q 'comments::click(this, at, shift)' "$ui/mod.rs"
grep -q 'Msg::LayersTitle, ToolbarAction::Layers' "$ui/toolbar.rs"
grep -q 'job.with_png(png).write_queued()' apps/lumora/src/capture_flow.rs
cp scripts/test_annotation_versions.rs "$out/tests.rs"
cp scripts/test_annotation_review.rs "$out/review_tests.rs"
sed 's/^mod panel;/mod panel { include!("review_tests.rs"); }/;s/pub(super) use panel::{Panel, WIDTH};/pub(super) use panel::Panel;/' "$ui/comments.rs" > "$out/comments.rs"
cp scripts/test_annotation_layers.rs "$out/layer_dialog.rs"
sed 's/^mod dialog;/mod dialog { include!("layer_dialog.rs"); }/' "$ui/layer_manager.rs" > "$out/layer_manager.rs"
cp "$ui/layers.rs" "$out/layers.rs"
sed 's/^mod dialog;/use crate::dialog;/;s/^enum Choice/pub(super) enum Choice/' "$ui/versions.rs" > "$out/versions.rs"
methods() {
    local file=$1 method
    shift
    for method in "$@"; do
        sed -n "/^    .*fn $method(/,/^    }$/p" "$file"
    done
}
{
    sed -n '/^pub struct EditorImage {/,/^}/p' "$events"
    echo 'enum EditorAction {'
    sed -n '/^    ExportReview(/p; /^    AnnotationVersions {/p; /^    Save(Box<EditorImage>),/p' "$events"
    echo '}'
    echo 'mod toolbar { use super::*;'
    sed -n '/^pub(crate) fn tool_tip(/,/^}/p' "$ui/toolbar.rs"
    echo '} mod layer_manager; #[allow(dead_code)] mod layers;'
    echo 'enum ToolbarAction { Versions, Layers, Review }'
    echo 'fn click(app: &Rc<App>, this: &Rc<State>) { invoke(app, this, ToolbarAction::Versions) }'
    echo 'fn invoke(app: &Rc<App>, this: &Rc<State>, action: ToolbarAction) {'
    echo 'let send = |action| app.dispatch(1, action); let ed = this.editor.borrow_mut();'
    echo 'match action {'
    sed -n '/^                ToolbarAction::Review => {/,/^                }/p' "$ui/mod.rs"
    sed -n '/^                ToolbarAction::Layers => {/,/^                }/p' "$ui/mod.rs"
    sed -n '/^                ToolbarAction::Versions => {/,/^                }/p' "$ui/mod.rs"
    echo '}}'
    echo 'mod doc_flow { use super::*;'
    sed -n '/^fn original_png(/,/^}/p; /^fn image_info(/,/^}/p; /^pub struct DocJob {/,/^}/p; /^impl DocJob {/,/^}/p' "$doc"
    echo 'pub(super) fn document_queue() -> Queue { Queue }'
    echo 'impl App {'
    methods "$doc" doc_job spawn_doc_write annotation_versions
    echo '}}'
    echo 'impl App {'
    echo 'fn dispatch(self: &Rc<Self>, id: u64, action: EditorAction) { match action {'
    sed -n '/^            EditorAction::ExportReview(/p; /^            EditorAction::AnnotationVersions {/p; /^            EditorAction::Save(img) =>/p' "$editor"
    echo '}}'
    methods "$editor" write_annotated export_review
    echo '}'
} > "$out/production.rs"
rustc --edition=2021 -D warnings --test -C codegen-units=1 -L "dependency=$deps" \
    --extern "lumora_core=$core" "$out/tests.rs" -o "$out/tests"
scratch=$(mktemp -d "$PWD/$out/cases.XXXXXXXX")
TMPDIR="$scratch" "$out/tests" --test-threads=1 "${@:3}"
rmdir "$scratch"
