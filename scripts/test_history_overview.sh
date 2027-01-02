#!/usr/bin/env bash
# Exercise the production history callbacks without AppKit, a real clock or a pasteboard.
# Pass a freshly built lumora_core rlib and its dependency directory, for example
# bash scripts/test_history_overview.sh target/debug/liblumora_core.rlib target/debug/deps
# Optional arguments after the dependency directory select tests by name.
# The history_metadata, history_watermark, history_palette, history_collage, history_long_image and history_mask cases use the capture crate's png dependency. If
# built separately from core, pass PNG_RLIB=path/to/libpng-*.rlib (one file).
# No Cargo invocation, network access, AppKit or user data is required.
set -euo pipefail
cd "$(dirname "$0")/.."
core=${1:?usage: test_history_overview.sh path/to/liblumora_core.rlib [dependency-dir]}
deps=${2:-$(dirname "$core")}
png_flags=()
png_libs=("$deps"/libpng-*.rlib)
png_lib=${PNG_RLIB:-${png_libs[0]}}
if [[ -f "$png_lib" ]]; then
    png_flags=(--cfg long_png_tests --extern "png=$png_lib" -L "dependency=$(dirname "$png_lib")")
elif [[ -n ${PNG_RLIB:-} || "${*:3}" == *history_metadata* || "${*:3}" == *history_watermark* || "${*:3}" == *history_palette* || "${*:3}" == *history_collage* || "${*:3}" == *history_long_image* || "${*:3}" == *history_mask* ]]; then
    echo 'Set PNG_RLIB to the png rlib used by lumora-capture.' >&2
    exit 2
fi
out=target/history-overview-test
mkdir -p "$out"
window=crates/lumora-ui/src/history_window.rs
flow=apps/lumora/src/history_flow.rs
tags=crates/lumora-ui/src/history_window/tags.rs
saved=crates/lumora-ui/src/history_window/saved_filters.rs

# Only the platform boundary is mocked. A renamed or missing method fails compilation.
methods() {
    local file=$1 name
    shift
    for name in "$@"; do
        sed -n "/^    .*fn $name(/,/^    }$/p" "$file"
    done
}
cp scripts/test_history_overview.rs "$out/tests.rs"
cp scripts/test_history_tags.rs "$out/tags.rs"
cp scripts/test_history_tag_rules.rs "$out/tag_rules_tests.rs"
cp scripts/test_history_projects.rs "$out/project_tests.rs"
sed '/^\/\/!/d; /^mod dialog;/d' crates/lumora-ui/src/history_window/projects.rs >"$out/project_ui.rs"
cp scripts/test_history_inbox.rs "$out/inbox_tests.rs"
cp scripts/test_history_audit.rs "$out/audit_tests.rs"
sed '/^\/\/!/d; /^mod dialog;/d' crates/lumora-ui/src/history_window/audit.rs >"$out/audit_ui.rs"
sed '/^\/\/!/d; /^mod dialog;/d' crates/lumora-ui/src/history_window/inbox.rs >"$out/inbox_ui.rs"
cp scripts/test_history_timeline.rs "$out/timeline_tests.rs"
sed '/^\/\/!/d; /^mod dialog;/d; /^pub use dialog::show;/d' \
    crates/lumora-ui/src/history_window/timeline.rs >"$out/timeline_ui.rs"
sed '/^\/\/!/d; /^mod dialog;/d; s/super::batch_templates::Choice/super::mock_batch_templates::Choice/' \
    crates/lumora-ui/src/history_window/tag_rules.rs >"$out/tag_rules_ui.rs"
# Exercise the real menu and on-disk transactions with synthetic modal input.
sed '/^\/\/!/d; /^mod dialog;/d' crates/lumora-ui/src/history_window/albums.rs >"$out/albums.rs"
cp scripts/test_history_albums.rs "$out/album_tests.rs"
sed '/^\/\/!/d; /^mod dialog;/d' crates/lumora-ui/src/history_window/calendar.rs >"$out/calendar.rs"
cp scripts/test_history_calendar.rs "$out/calendar_tests.rs"
cp scripts/test_history_archive.rs "$out/archive_tests.rs"
cp scripts/test_history_maintenance.rs "$out/maintenance_tests.rs"
cp scripts/test_history_near.rs "$out/near_tests.rs"
cp scripts/test_history_cleanup.rs "$out/cleanup_tests.rs"
sed -n '/^pub enum Choice {/,/^}/p; /^fn suggestions(/,/^}/p; /^fn guidance(/,/^}/p' \
    crates/lumora-ui/src/history_window/duplicates.rs >"$out/near_labels.rs"
cp scripts/test_history_ocr_replace.rs "$out/ocr_replace_tests.rs"
cp scripts/test_history_ocr_review.rs "$out/ocr_review_tests.rs"
if (( ${#png_flags[@]} )); then
    cp scripts/test_history_metadata.rs "$out/metadata_tests.rs"
    sed '/^\/\/!/d; /^use objc2_app_kit/d' crates/lumora-ui/src/history_window/metadata_inspector.rs >"$out/metadata_inspector.rs"
    sed '/^\/\/!/d' crates/lumora-capture/src/image/metadata.rs >"$out/metadata_png.rs"
    sed '/^\/\/!/d; s/^use lumora_capture::image;/use super::{metadata_png as image, lumora_ui};/; s/^use lumora_ui::history_window::metadata_inspector;/use super::metadata_inspector;/' \
        apps/lumora/src/history_flow/metadata.rs >"$out/metadata_flow.rs"
    cp scripts/test_history_mask.rs "$out/mask_tests.rs"
    sed '/^\/\/!/d; s/^use lumora_capture::{image, ocr};/use super::{mask_pixels as image, mask_ocr as ocr};/; s/^use lumora_ui::history_window::mask;/use super::{mask, lumora_ui, objc2};/' \
        apps/lumora/src/history_flow/mask.rs >"$out/mask_flow.rs"
    sed '/^\/\/!/d; /^mod dialog;/d' crates/lumora-ui/src/history_window/mask.rs >"$out/mask_dialog.rs"
    cp scripts/test_history_palette.rs "$out/palette_tests.rs"
    sed '/^\/\/!/d; /^mod dialog;/d' crates/lumora-ui/src/history_window/palette.rs >"$out/palette_dialog.rs"
    sed '/^\/\/!/d; s/^use lumora_capture::{clipboard, image};/use super::{lumora_capture::clipboard, long_pixels as image, objc2};/; s/^use lumora_ui::history_window::palette::Panel;/use super::history_palette::Panel;/' \
        apps/lumora/src/history_flow/palette.rs >"$out/palette_flow.rs"
    cp scripts/test_history_watermark.rs "$out/watermark_tests.rs"
    sed '/^\/\/!/d; /^mod dialog;/d' crates/lumora-ui/src/history_window/watermark.rs >"$out/watermark_dialog.rs"
    sed '/^\/\/!/d; s/^use lumora_capture::image;/use super::{long_pixels as image, lumora_ui};/; s/long_image::decode/long_flow::decode/; s/^use lumora_ui::history_window::watermark/use super::watermark/' \
        apps/lumora/src/history_flow/watermark.rs >"$out/watermark_flow.rs"
    cp scripts/test_history_collage.rs "$out/collage_tests.rs"
    sed '/^\/\/!/d; /^mod dialog;/d; /^mod caption;/d' crates/lumora-ui/src/history_window/collage.rs >"$out/collage_dialog.rs"
    cp scripts/test_history_long_image.rs "$out/long_image_tests.rs"
    sed '/^\/\/!/d; /^mod dialog;/d' crates/lumora-ui/src/history_window/long_image.rs >"$out/long_dialog.rs"
    sed '/^\/\/!/d' crates/lumora-capture/src/image/long_png.rs >"$out/long_png.rs"
    sed '/^\/\/!/d; s/^use lumora_capture::image;/use super::long_pixels as image;/; s/^use lumora_ui::history_window::{collage as comparison, long_image};/use super::{comparison, long_image, lumora_ui, objc2};/' \
        apps/lumora/src/history_flow/long_image.rs >"$out/long_flow.rs"
fi
sed '/^\/\/!/d; /^use objc2_app_kit/d; /^fn edit(/,/^}/d' \
    crates/lumora-ui/src/history_window/ocr_review.rs >"$out/ocr_review_dialog.rs"
cp scripts/test_history_ocr_entities.rs "$out/ocr_entities_tests.rs"
cp scripts/test_history_ocr_workbench.rs "$out/ocr_workbench_tests.rs"
sed '/^\/\/!/d; /^use objc2_app_kit/d; /^fn show(/,$d' \
    crates/lumora-ui/src/history_window/ocr_workbench.rs >"$out/ocr_workbench_dialog.rs"
cp scripts/test_history_ocr_hits.rs "$out/ocr_hits_tests.rs"
sed -n '/^fn counter(/,/^}/p; /^fn focus(/,/^}/p' crates/lumora-ui/src/history_window/ocr_hits.rs | sed 's/^fn focus(/pub(super) fn focus(/' >"$out/ocr_hits_geometry.rs"
cp scripts/test_history_ocr_table.rs "$out/ocr_table_tests.rs"
cp scripts/test_history_ocr_translation.rs "$out/ocr_translation_tests.rs"
sed '/^\/\/!/d; /^mod dialog;/d' crates/lumora-ui/src/history_window/ocr_translation.rs >"$out/ocr_translation_dialog.rs"
sed '/^\/\/!/d; /^use objc2_app_kit/d; /^fn edit(/,/^}/d' \
    crates/lumora-ui/src/history_window/ocr_table.rs >"$out/ocr_table_dialog.rs"
sed '/^\/\/!/d; /^use objc2_app_kit/d; /^fn choose(/,/^}/d' \
    crates/lumora-ui/src/history_window/ocr_entities.rs >"$out/ocr_entities_dialog.rs"
sed '/^\/\/!/d; /^use objc2_app_kit/d; /^fn edit(/,/^}/d' \
    crates/lumora-ui/src/history_window/ocr_replace.rs >"$out/ocr_replace_dialog.rs"
# Exercise the real Organize actions, report, confirmations and app flows.
# The template text field, alert buttons and scroll view are simulated.
sed '/^\/\/!/d; /^use objc2_app_kit/d; /^pub(super) fn edit(/,/^}/d' \
    crates/lumora-ui/src/history_window/rename.rs >"$out/rename_dialog.rs"
sed '/^\/\/!/d; /^use objc2_app_kit/d' \
    crates/lumora-ui/src/history_window/integrity.rs >"$out/integrity_dialog.rs"
cp scripts/test_history_backup.rs "$out/backup_tests.rs"
cp scripts/test_history_statistics.rs "$out/statistics_tests.rs"
cp scripts/test_history_exports.rs "$out/exports.rs"
cp scripts/test_history_notes.rs "$out/notes_tests.rs"
cp scripts/test_ocr_rules.rs "$out/ocr_rules_tests.rs"
# Keep the real rule editor, preview and copy decisions. Substitute the
# modal controls and the system pasteboard at their platform boundaries.
sed '/^\/\/!/d; /^mod dialog;/d; /^use objc2::MainThreadMarker;/d' \
    crates/lumora-ui/src/ocr_rules.rs >"$out/ocr_rules_flow.rs"
{
    echo 'impl State {'
    methods crates/lumora-ui/src/text_result.rs copy_text
    echo '}'
} >"$out/ocr_panel_copy.rs"
cp scripts/test_history_presets.rs "$out/presets.rs"
cp scripts/test_template_transfer.rs "$out/template_transfer.rs"
{
    sed -n '/^pub struct ThumbRequest {/,/^}/p; /^pub enum HistoryAction {/,/^}/p' crates/lumora-ui/src/events.rs
    sed -n '/^pub const PAGE: usize = /p' "$window"
    sed -n '/^const FIRST_FILTER: usize = /p' "$saved"
    sed -n '/^fn add_names(/,/^}$/p' "$saved"
    echo 'impl SavedFilterControls {'
    methods "$saved" sync relabel | sed 's/pub(super) fn/fn/'
    echo '}'
    echo 'mod history_keys { use super::*;'
    sed -n '/^pub(crate) fn restore(/,/^}$/p' crates/lumora-ui/src/history_keys.rs
    echo '}'
    echo '#[allow(dead_code)] mod history_labels {'
    sed '/^#\[cfg(test)\]/,$d' crates/lumora-ui/src/history_labels.rs
    echo '} use history_labels::HistoryLabels;'
    echo 'include!("tags.rs");'
    echo 'include!("tag_rules_tests.rs");'
    echo 'include!("project_tests.rs");'
    echo 'include!("inbox_tests.rs");'
    echo 'include!("audit_tests.rs");'
    echo 'mod audit_flow {'
    sed '/^\/\/!/d; s/^use lumora_ui::/use super::lumora_ui::/' apps/lumora/src/history_flow/audit.rs
    echo '}'
    echo 'mod inbox_flow {'
    sed '/^\/\/!/d; s/^use lumora_ui::/use super::lumora_ui::/' apps/lumora/src/history_flow/inbox.rs
    echo '}'
    echo 'mod projects_flow {'
    sed '/^\/\/!/d; s/^use lumora_ui::/use super::lumora_ui::/' apps/lumora/src/history_flow/projects.rs
    echo '}'
    echo 'include!("timeline_tests.rs");'
    echo 'mod tag_rules_flow {'
    sed '/^\/\/!/d; s/^use lumora_ui::/use super::lumora_ui::/' apps/lumora/src/history_flow/tag_rules.rs
    echo '}'
    echo 'mod albums { include!("albums.rs"); include!("album_tests.rs"); }'
    echo 'mod calendar { include!("calendar.rs"); include!("calendar_tests.rs"); }'
    echo 'include!("exports.rs");'
    echo 'include!("notes_tests.rs");'
    echo 'include!("ocr_rules_tests.rs");'
    echo 'mod note_flow { use super::lumora_ui;'
    sed '/^\/\/!/d; s/^use lumora_ui::/use super::lumora_ui::/' apps/lumora/src/history_flow/notes.rs
    echo '}'
    echo 'mod note_labels { use super::*; use history::NotePreview;'
    sed -n '/^fn preview_text(/,/^}/p' crates/lumora-ui/src/history_window/notes.rs | sed 's/^fn /pub(super) fn /'
    echo '}'
    echo 'include!("backup_tests.rs");'
    echo 'include!("statistics_tests.rs");'
    sed -n '/^fn content(/,/^}/p' crates/lumora-ui/src/history_window/statistics.rs
    echo 'include!("archive_tests.rs");'
    echo 'include!("maintenance_tests.rs");'
    if (( ${#png_flags[@]} )); then
        echo 'include!("metadata_tests.rs");'
        echo 'include!("mask_tests.rs");'
        echo 'mod mask_flow { include!("mask_flow.rs"); }'
        echo 'include!("long_image_tests.rs");'
        echo 'include!("palette_tests.rs");'
        echo 'mod palette_flow { include!("palette_flow.rs"); }'
        echo 'include!("watermark_tests.rs");'
        echo 'mod watermark_flow { include!("watermark_flow.rs"); }'
        echo 'include!("collage_tests.rs");'
        echo 'mod long_flow { include!("long_flow.rs"); }'
    fi
    echo 'include!("near_tests.rs");'
    echo 'include!("cleanup_tests.rs");'
    echo 'mod cleanup_flow {'
    sed '/^\/\/!/d; s/^use lumora_ui::history_window::duplicates/use super::near_dialog/' apps/lumora/src/history_flow/cleanup.rs
    echo '}'
    echo 'mod near_flow {'
    sed '/^\/\/!/d; s/^use lumora_ui::history_window::duplicates/use super::near_dialog/; s/^use lumora_capture::image::bgra_pixels/use super::near_mock::bgra_pixels/' \
        apps/lumora/src/history_flow/duplicates.rs
    echo '}'
    echo 'include!("ocr_replace_tests.rs");'
    echo 'include!("ocr_review_tests.rs");'
    echo 'include!("ocr_entities_tests.rs");'
    echo 'include!("ocr_workbench_tests.rs");'
    echo 'mod ocr_workbench_flow { use super::lumora_capture;'
    sed '/^\/\/!/d; s/^use lumora_ui::/use super::lumora_ui::/' apps/lumora/src/history_flow/ocr_workbench.rs
    echo '}'
    echo 'include!("ocr_table_tests.rs");'
    echo 'include!("ocr_hits_tests.rs");'
    echo 'include!("ocr_translation_tests.rs");'
    echo 'mod ocr_translation_flow { use super::lumora_capture;'
    sed '/^\/\/!/d; s/^use lumora_ui::/use super::lumora_ui::/' apps/lumora/src/history_flow/ocr_translation.rs
    echo '}'
    echo 'mod ocr_entities_flow {'
    sed '/^\/\/!/d; s/^use lumora_ui::/use super::lumora_ui::/' apps/lumora/src/history_flow/ocr_entities.rs
    echo '}'
    echo 'mod ocr_replace_flow { use super::{lumora_capture, objc2};'
    sed '/^\/\/!/d; s/^use lumora_ui::/use super::lumora_ui::/' apps/lumora/src/history_flow/ocr_replace.rs
    echo '}'
    echo 'mod integrity_flow { use super::lumora_ui;'
    sed '/^\/\/!/d' apps/lumora/src/history_flow/integrity.rs
    echo '}'
    sed -n '/^fn rename_error_message(/,/^}/p' "$flow"
    echo 'mod archive { use super::lumora_ui;'
    sed '/^\/\/!/d' apps/lumora/src/history_flow/archive.rs
    echo '}'
    echo 'mod archive_labels { use super::*; use history::{ArchiveRules,ArchivePlan};'
    sed -n '/^fn preview_text(/,/^}/p' crates/lumora-ui/src/history_window/archive.rs | sed 's/^fn /pub(super) fn /'
    echo '}'
    echo 'mod backup { use super::lumora_ui;'
    sed '/^\/\/!/d' apps/lumora/src/history_flow/backup.rs
    echo '}'
    sed -n '/^fn preview_text(/,/^}/p' crates/lumora-ui/src/history_window/backup.rs
    echo 'mod template_transfer { include!("template_transfer.rs");'
    echo 'mod lumora_ui { pub mod editor { pub mod template_import { use super::super::super::*;'
    echo '#[allow(non_upper_case_globals)] const NSAlertSecondButtonReturn: isize = 2;'
    echo '#[allow(non_upper_case_globals)] const NSAlertThirdButtonReturn: isize = 3;'
    sed '/^\/\/!/d; /^use objc2/d; /^use lumora_core::i18n/d' crates/lumora-ui/src/editor/template_import.rs
    echo '}}} impl Editor {'
    methods crates/lumora-ui/src/editor/mod.rs check_template_import
    echo '} impl App {'
    methods apps/lumora/src/editor_flow.rs export_templates is_local_template_file import_templates
    echo '}}'
    echo 'mod editor { use super::{Tool, Msg};'
    sed -n '/^pub(crate) fn tool_tip(/,/^}/p' crates/lumora-ui/src/editor/toolbar.rs
    echo '}'
    echo 'include!("presets.rs");'
    echo 'mod batch_labels { use super::*; use lumora_core::annotate::template::TemplateLibrary; use history::annotation::{Change, CheckedAnnotations, Outcome, Report};'
    sed -n '/^fn choices(/,/^}/p; /^fn preview(/,/^}/p; /^pub enum Choice /,/^}/p; /^fn outcome_label(/,/^}/p; /^fn style_label(/,/^}/p; /^fn change_lines(/,/^}/p; /^fn summary(/,/^}/p' crates/lumora-ui/src/history_window/batch_templates.rs | sed 's/^fn /pub(super) fn /'
    echo '}'
    echo 'impl MockEditorWindow {'
    methods crates/lumora-ui/src/editor/mod.rs apply_history_template
    echo '}'
    echo '#[derive(Default)]'
    sed -n '/^struct VersionedIndex {/,/^}/p; /^type SharedIndex = /p; /^impl VersionedIndex {/,/^}/p' "$flow"
    sed -n '/^enum OcrUpdate {/,/^}/p; /^enum PreferenceEdit {/,/^}/p' "$flow"
    sed -n '/^struct ListExport {/,/^}/p; /^impl ListExport {/,/^}/p' "$flow"
    sed -n '/^fn render_markdown(/,/^}/p; /^fn render_csv(/,/^}/p; /^fn render_json(/,/^}/p; /^fn render_tsv(/,/^}/p' "$flow"
    sed -n '/^fn local_capture_dates(/,/^}/p' "$flow"
    sed -n '/^fn tag_commands(/,/^}/p; /^fn replacement_name</,/^}/p; /^fn rename_action(/,/^}/p' "$tags"
    echo 'impl TagControls {'
    methods "$tags" set_editable sync relabel set_labels update_menu follow_change | sed 's/pub(super) fn/fn/'
    echo '}'
    echo 'impl State {'
    methods "$tags" choose_tag update_untagged delete_tag checked_tag apply_tag replace_tag
    methods "$tags" organize_commands configure_organize organize | sed 's/pub(super) fn/fn/'
    methods "$saved" saved_filter_action
    methods "$window" configure_time_range configure_sort update_sort sync_reset_controls
    methods "$window" update_status update_tag_status update_ocr_length sync_status
    methods "$window" copy_text_action copy_visible_text resolve_open
    methods crates/lumora-ui/src/history_window/keyboard.rs item_action
    methods "$window" configure_presets annotation_target annotate_with_preset
    methods "$window" sync_checks
    methods "$window" update_result_status show_all_captures sync_filters sync_filter_checkboxes update_text_filter sync_snippets update_query
    methods "$window" selected_paths toggle_cell toggle_selection show_more select_all set_favorites export_selection export_ocr_selection export_selected_markdown export_selected_tsv
    methods "$window" unfavorite_targets unfavorite_checked update_export_controls export_selected_csv export_selected_json export_selected_list
    methods "$window" overview_line show_overview item_at restored_index refresh_overview refresh_grid watch_clock rebuild rebuild_at \
        update_time_range apply_time_range rebuild_filtered \
        copy_overview copy_filtered_ocr copy_selected_ocr copy_selected_json copy_selected_tsv copy_selected_csv copy_selected_paths snapshot_copy_action \
        copy_favorite_list copy_ocr_markdown ocr_selection_action update_selection_summary update_selection_controls
    echo '}'
    echo 'impl HistoryWindow {'
    methods "$window" relabel set_ocr_export_busy set_snapshot set_snapshot_with_tag_change try_patch_ocr set_duplicate_busy
    echo '}'
    echo 'impl History {'
    methods "$flow" close_window begin_ocr_export finish_ocr_export
    echo '}'
    echo 'impl App {'
    methods apps/lumora/src/app.rs pending_history_copy_or_close pending_history_favorite_or_close pending_history_batch_tag_or_close
    echo 'fn dispatch_maintenance(self: &Rc<Self>, action: HistoryAction) { match action {'
    sed -n '/^            HistoryAction::RenameScreenshots(/,/^            HistoryAction::CheckIntegrity /p' "$flow" |
        sed '/HistoryAction::InspectMetadata\|HistoryAction::PickColors\|HistoryAction::WatermarkScreenshots\|HistoryAction::CompareScreenshots\|HistoryAction::StitchScreenshots\|HistoryAction::MaskScreenshots/i\            #[cfg(long_png_tests)]'
    echo '_ => panic!("unexpected maintenance action"), } }'
    methods "$flow" history_rename_screenshots history_undo_rename history_window_timeline
    echo 'fn dispatch_checked_copy(&self, action: HistoryAction) { match action {'
    sed -n '/^            HistoryAction::CopyVisibleText(/,/^            HistoryAction::ExportOcrMarkdown(/{
        /HistoryAction::ExportOcrMarkdown(/!p
    }' "$flow"
    echo '_ => panic!("unexpected checked copy action"), } }'
    echo 'fn dispatch_text(self: &Rc<Self>, action: HistoryAction) { match action {'
    sed -n '/^            HistoryAction::CopyText(/p' "$flow"
    echo '_ => panic!("unexpected single OCR action"), } }'
    methods "$flow" history_item history_copy_text history_ocr_current history_table
    methods "$flow" history_copy_visible_text history_copy_plain_text
    methods apps/lumora/src/capture_flow.rs copy_recognition
    echo 'fn dispatch_preset(self: &Rc<Self>, action: HistoryAction) { match action {'
    sed -n '/^            HistoryAction::Reopen(/,/^            HistoryAction::AnnotationHint(/p' "$flow"
    echo '_ => panic!("unexpected preset action"), } }'
    methods "$flow" history_reopen history_locate_ocr history_check_exists history_apply_templates history_template_page history_commit_templates
    methods apps/lumora/src/editor_flow.rs open_editor_with_template
    echo 'fn dispatch_checked_export(&self, action: HistoryAction) { match action {'
    sed -n '/^            HistoryAction::ExportSelectedCsv(/,/^            HistoryAction::DeleteMany(paths)/ { /^            HistoryAction::DeleteMany(paths)/!p; }' "$flow"
    echo '_ => panic!("unexpected checked export action"), } }'
    methods "$flow" history_export_selected history_export_package history_statistics
    echo 'fn dispatch_favorite(self: &Rc<Self>, action: HistoryAction) { match action {'
    sed -n '/^            HistoryAction::SetFavorite {/,/^            HistoryAction::SetTag {/ { /HistoryAction::SetTag {/!p; }' "$flow"
    echo '_ => panic!("unexpected favorite action"), } }'
    echo 'fn dispatch_tag(self: &Rc<Self>, action: HistoryAction) { match action {'
    sed -n '/^            HistoryAction::SetTag {/,/^            HistoryAction::DeleteTag /p' "$flow"
    echo '_ => panic!("unexpected tag action"), } }'
    methods "$flow" history_open history_edit_tag history_favorite_hint history_tag_hint history_save_preferences history_loaded publish_history show_history_snapshot finish_history_ocr
    methods "$flow" relabel_history history_copy_guard history_copy_guard_at history_copy_overview history_copy_filtered_ocr history_copy_selected_ocr \
        history_copy_selected_json history_copy_selected_tsv history_copy_selected_csv history_copy_selected_paths \
        history_copy_list history_copy_favorite_list history_copy_ocr_markdown history_export_ocr_markdown
    echo '}'
} >> "$out/tests.rs"
rustc --edition=2021 --test -C codegen-units=1 -L "dependency=$deps" --extern "lumora_core=$core" \
    "${png_flags[@]}" "$out/tests.rs" -o "$out/tests"
# Keep the simulated index under the project, even when invoked from a user shell.
scratch=$(mktemp -d "$PWD/$out/cases.XXXXXXXX")
TMPDIR="$scratch" "$out/tests" --test-threads=1 "${@:3}"
rmdir "$scratch"
