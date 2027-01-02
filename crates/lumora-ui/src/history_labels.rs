//! Share action prefixes across a grid and immutable thumbnail labels within each tile.
use std::borrow::Cow;
use std::cell::OnceCell;

use lumora_core::format;
use lumora_core::history::HistoryItem;
use lumora_core::i18n::{format_args_into, Language, Msg};

/// Cocoa indexes strings by UTF-16 code units, including surrogate pairs.
pub(crate) fn highlight_ranges(hit: &lumora_core::history::SearchSnippet) -> impl Iterator<Item = (usize, usize)> + '_ {
    hit.highlights
        .iter()
        .map(|range| (hit.text[..range.start].encode_utf16().count(), hit.text[range.clone()].encode_utf16().count()))
}

/// Lead with tags so the first one remains visible on a narrow tile.
/// The tooltip exposes the same line without truncation.
pub(crate) fn metadata(item: &HistoryItem, date: String) -> String {
    let mut parts: Vec<_> = item.tags.iter().map(|name| format!("#{name}")).collect();
    if let Some(style) = item.annotation_template {
        let label = lumora_core::annotate::AnnotationTemplate::presets()
            .into_iter()
            .find_map(|(msg, preset)| (preset == style).then_some(msg))
            .unwrap_or(Msg::HistoryPersonalStyle);
        parts.insert(0, lumora_core::i18n::tr(label).to_owned());
    }
    if !item.details.note.is_empty() {
        parts.insert(0, item.details.note.clone());
    }
    parts.push(date);
    parts.push(format::file_size(item.size_bytes));
    if let Some((w, h)) = item.dimensions() {
        parts.push(format::dimensions(w, h));
    }
    parts.join(" · ")
}

pub(crate) struct HistoryTip {
    pub(crate) text: &'static str,
    // A byte boundary immediately after the translated action and separator.
    prefix_len: Option<usize>,
    label: String,
}

/// Resolve button tips once per grid, in the same language as its templates.
pub(crate) struct HistoryTips {
    pub(crate) select: HistoryTip,
    pub(crate) add_favorite: HistoryTip,
    pub(crate) remove_favorite: HistoryTip,
    pub(crate) reopen: HistoryTip,
    pub(crate) play: HistoryTip,
    pub(crate) copy: HistoryTip,
    pub(crate) copy_text: HistoryTip,
    pub(crate) share: HistoryTip,
    pub(crate) show: HistoryTip,
    pub(crate) trim: HistoryTip,
    pub(crate) trash: HistoryTip,
}

impl HistoryTips {
    pub(crate) fn new(language: Language) -> Self {
        // For "{0}<separator>{1}" all rows share the entire action prefix.
        let separator = Msg::HistoryItemAction.text(language).strip_prefix("{0}").and_then(|s| s.strip_suffix("{1}"));
        let tip = |msg: Msg| {
            let text = msg.text(language);
            let mut label = String::new();
            let prefix_len = separator.map(|sep| {
                // Leave room for a typical capture name. Longer names grow it as needed.
                label.reserve(text.len() + sep.len() + 32);
                label.push_str(text);
                label.push_str(sep);
                label.len()
            });
            HistoryTip { text, prefix_len, label }
        };
        Self {
            select: tip(Msg::HistorySelectItem),
            add_favorite: tip(Msg::HistoryAddFavorite),
            remove_favorite: tip(Msg::HistoryRemoveFavorite),
            reopen: tip(Msg::HistoryReopen),
            play: tip(Msg::HistoryPlay),
            copy: tip(Msg::Copy),
            copy_text: tip(Msg::HistoryCopyText),
            share: tip(Msg::ShareLocal),
            show: tip(Msg::HistoryShowInFinder),
            trim: tip(Msg::HistoryTrim),
            trash: tip(Msg::HistoryMoveToTrash),
        }
    }
}

pub(crate) struct HistoryLabels {
    language: Language,
    // Indexed by selection state.
    parts: [Option<(&'static str, &'static str)>; 2],
    text: String,
}

/// Share the open button's immutable label with the unselected thumbnail.
/// Only tiles that have been selected need a second copy.
pub(crate) struct ThumbnailLabels<T> {
    language: Language,
    pub(crate) plain: T,
    selected: OnceCell<T>,
}

impl<T: Clone> ThumbnailLabels<T> {
    pub(crate) fn new(language: Language, plain: T) -> Self {
        Self { language, plain, selected: OnceCell::new() }
    }

    pub(crate) fn for_state(&self, language: Language, selected: bool, make: impl FnOnce() -> T) -> Cow<'_, T> {
        // Settings can change before the next rebuild. Keep the old pair
        // together and format the current language on demand in that case.
        if language != self.language {
            return Cow::Owned(make());
        }
        if !selected {
            return Cow::Borrowed(&self.plain);
        }
        Cow::Borrowed(self.selected.get_or_init(make))
    }
}

impl HistoryLabels {
    pub(crate) fn new(language: Language) -> Self {
        Self { language, parts: [None; 2], text: String::new() }
    }

    pub(crate) fn plain<'a>(&'a mut self, tip: &'a mut HistoryTip, name: &str) -> &'a str {
        let Some(len) = tip.prefix_len else {
            return self.action(tip.text, name, false);
        };
        // Each action keeps its prefix across rows. Only replace the file name.
        tip.label.truncate(len);
        tip.label.push_str(name);
        &tip.label
    }

    /// Use the same language for the action, the template and the cache lookup.
    // Keep path lookup and formatting out of the hot selection loop.
    #[inline(never)]
    pub(crate) fn thumbnail(&mut self, item: &HistoryItem, selected: bool) -> &str {
        let action = if item.is_editable() { Msg::HistoryReopen } else { Msg::HistoryPlay };
        self.action(action.text(self.language), &item.display_title(), selected)
    }

    pub(crate) fn action(&mut self, action: &str, name: &str, selected: bool) -> &str {
        let slot = &mut self.parts[usize::from(selected)];
        let (separator, suffix) = if let Some(parts) = *slot {
            parts
        } else {
            let msg = if selected { Msg::HistoryItemSelected } else { Msg::HistoryItemAction };
            let template = msg.text(self.language);
            // Use the general formatter if a translation changes field order.
            let Some(parts) = template.strip_prefix("{0}").and_then(|rest| rest.split_once("{1}")) else {
                self.text = format_args_into(template, &[&action, &name]);
                return &self.text;
            };
            *slot = Some(parts);
            parts
        };
        self.text.clear();
        self.text.reserve(action.len() + separator.len() + name.len() + suffix.len());
        self.text.push_str(action);
        self.text.push_str(separator);
        self.text.push_str(name);
        self.text.push_str(suffix);
        &self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_shows_literal_tags_and_keeps_the_original_details() {
        use lumora_core::history::{FileMeta, ItemKind};
        let mut item = HistoryItem::new("mock.png".into(), ItemKind::Screenshot, FileMeta::default());
        item.width_px = Some(200);
        item.height_px = Some(100);
        let original = metadata(&item, "Today".into());
        assert_eq!(original, format!("Today · {} · {}", format::file_size(0), format::dimensions(200, 100)));
        item.tags.extend(["示例 {0}".to_owned(), "All Tags".to_owned()]);
        assert_eq!(metadata(&item, "Today".into()), format!("#All Tags · #示例 {{0}} · {original}"));
    }

    #[test]
    fn all_history_actions_match_the_translations_and_preserve_literal_names() {
        for lang in Language::ALL {
            let mut labels = HistoryLabels::new(lang);
            let tips = HistoryTips::new(lang);
            for (mut tip, msg) in [
                (tips.select, Msg::HistorySelectItem),
                (tips.add_favorite, Msg::HistoryAddFavorite),
                (tips.remove_favorite, Msg::HistoryRemoveFavorite),
                (tips.reopen, Msg::HistoryReopen),
                (tips.play, Msg::HistoryPlay),
                (tips.copy, Msg::Copy),
                (tips.copy_text, Msg::HistoryCopyText),
                (tips.share, Msg::ShareLocal),
                (tips.show, Msg::HistoryShowInFinder),
                (tips.trim, Msg::HistoryTrim),
                (tips.trash, Msg::HistoryMoveToTrash),
            ] {
                let action = tip.text;
                assert_eq!(action, msg.text(lang));
                for name in ["截圖 {0}, {1} 📸.png", "A�.mp4", "", "x"] {
                    for selected in [false, true, false] {
                        let key = if selected { Msg::HistoryItemSelected } else { Msg::HistoryItemAction };
                        let expected = format_args_into(key.text(lang), &[&action, &name]);
                        assert_eq!(labels.action(action, name, selected), expected);
                        if !selected {
                            assert_eq!(labels.plain(&mut tip, name), expected);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn replacing_a_name_keeps_each_prefix_and_owned_thumbnail_intact() {
        let long = "畫面📸{1}".repeat(80);
        for lang in Language::ALL {
            let mut labels = HistoryLabels::new(lang);
            let mut tips = HistoryTips::new(lang);
            let original = labels.plain(&mut tips.reopen, &long).to_owned();
            for name in ["", "a", "{0}，{1}", "圖�.mov", long.as_str(), "x"] {
                for tip in [&mut tips.play, &mut tips.reopen, &mut tips.copy] {
                    let expected = format_args_into(Msg::HistoryItemAction.text(lang), &[&tip.text, &name]);
                    assert_eq!(labels.plain(tip, name), expected);
                }
            }
            assert_eq!(original, labels.action(tips.reopen.text, &long, false));
        }
    }

    #[test]
    fn a_tip_without_a_reusable_prefix_uses_the_full_template() {
        for lang in Language::ALL {
            let mut labels = HistoryLabels::new(lang);
            let mut tip = HistoryTip { text: Msg::HistoryReopen.text(lang), prefix_len: None, label: String::new() };
            let expected = format_args_into(Msg::HistoryItemAction.text(lang), &[&tip.text, &"畫面-{1}.png"]);
            assert_eq!(labels.plain(&mut tip, "畫面-{1}.png"), expected);
        }
    }

    #[test]
    fn a_new_batch_uses_its_own_language_and_buffer() {
        let mut english = HistoryLabels::new(Language::En);
        let mut chinese = HistoryLabels::new(Language::ZhHant);
        let first = english.action("Play", "a.mov", true);
        assert_eq!(chinese.action("播放", "b.mov", false), "播放，b.mov");
        assert_eq!(first, "Play, a.mov, selected");
    }

    #[test]
    fn thumbnail_states_survive_buffer_reuse_and_keep_the_open_button_plain() {
        for lang in Language::ALL {
            let mut labels = HistoryLabels::new(lang);
            let long = "圖📸".repeat(80);
            for (msg, name) in [
                (Msg::HistoryReopen, "截圖 {1}, {0}.png"),
                (Msg::HistoryPlay, "A�.mov"),
                (Msg::HistoryReopen, ""),
                (Msg::HistoryPlay, long.as_str()),
            ] {
                let tip = msg.text(lang);
                let mut tips = HistoryTips::new(lang);
                let action = if msg == Msg::HistoryPlay { &mut tips.play } else { &mut tips.reopen };
                let tile = ThumbnailLabels::new(lang, labels.plain(action, name).to_owned());
                let plain = format_args_into(Msg::HistoryItemAction.text(lang), &[&tip, &name]);
                let selected = format_args_into(Msg::HistoryItemSelected.text(lang), &[&tip, &name]);
                let mut builds = 0;
                for state in [false, true, false, false, true, false] {
                    labels.action(Msg::Copy.text(lang), "another.png", false);
                    let label = tile.for_state(lang, state, || {
                        assert!(state);
                        builds += 1;
                        labels.action(tip, name, state).to_owned()
                    });
                    assert_eq!(label.as_ref(), if state { &selected } else { &plain });
                    assert_eq!(tile.plain, plain);
                    assert_eq!(std::ptr::eq(label.as_ref(), &tile.plain), !state);
                }
                assert_eq!(builds, 1);
            }
        }
    }

    #[test]
    fn thumbnail_misses_use_the_batch_language_for_both_fields() {
        use lumora_core::history::{FileMeta, ItemKind};

        for lang in Language::ALL {
            let mut labels = HistoryLabels::new(lang);
            for (kind, msg) in [
                (ItemKind::Screenshot, Msg::HistoryReopen),
                (ItemKind::Document, Msg::HistoryReopen),
                (ItemKind::Recording, Msg::HistoryPlay),
            ] {
                let name = "畫面 {1} 📸.mov";
                let item = HistoryItem::new(name.into(), kind, FileMeta::default());
                for selected in [true, false] {
                    let key = if selected { Msg::HistoryItemSelected } else { Msg::HistoryItemAction };
                    let expected = format_args_into(key.text(lang), &[&msg.text(lang), &name]);
                    assert_eq!(labels.thumbnail(&item, selected), expected);
                }
            }
        }
    }

    #[test]
    fn changing_language_before_or_after_first_selection_keeps_both_labels_local() {
        for original in Language::ALL {
            let mut labels = HistoryLabels::new(original);
            let tile = ThumbnailLabels::new(
                original,
                labels.action(Msg::HistoryPlay.text(original), "a.mov", false).to_owned(),
            );
            for lang in Language::ALL.into_iter().chain([original]) {
                let mut current = HistoryLabels::new(lang);
                let tip = Msg::HistoryPlay.text(lang);
                for selected in [true, false, true] {
                    let label = tile.for_state(lang, selected, || current.action(tip, "a.mov", selected).to_owned());
                    let msg = if selected { Msg::HistoryItemSelected } else { Msg::HistoryItemAction };
                    assert_eq!(label.as_str(), format_args_into(msg.text(lang), &[&tip, &"a.mov"]));
                    assert_eq!(matches!(label, Cow::Borrowed(_)), lang == original);
                }
            }
        }
    }
}
