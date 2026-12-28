//! Share action prefixes across a grid and immutable thumbnail labels within each tile.
use std::borrow::Cow;
use std::cell::OnceCell;

use lumora_core::i18n::{format_args_into, Language, Msg};

pub(crate) struct HistoryTip {
    pub(crate) text: &'static str,
    prefix: Option<String>,
}

/// Resolve the eight button tips once per grid, in the same language as its templates.
pub(crate) struct HistoryTips {
    pub(crate) select: HistoryTip,
    pub(crate) reopen: HistoryTip,
    pub(crate) play: HistoryTip,
    pub(crate) copy: HistoryTip,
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
            HistoryTip { text, prefix: separator.map(|sep| format!("{text}{sep}")) }
        };
        Self {
            select: tip(Msg::HistorySelectItem),
            reopen: tip(Msg::HistoryReopen),
            play: tip(Msg::HistoryPlay),
            copy: tip(Msg::Copy),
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
        Cow::Borrowed(if selected { self.selected.get_or_init(make) } else { &self.plain })
    }
}

impl HistoryLabels {
    pub(crate) fn new(language: Language) -> Self {
        Self { language, parts: [None; 2], text: String::new() }
    }

    pub(crate) fn plain(&mut self, tip: &HistoryTip, name: &str) -> &str {
        let Some(prefix) = &tip.prefix else {
            return self.action(tip.text, name, false);
        };
        self.text.clear();
        self.text.reserve(prefix.len() + name.len());
        self.text.push_str(prefix);
        self.text.push_str(name);
        &self.text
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
    fn all_history_actions_match_the_translations_and_preserve_literal_names() {
        for lang in Language::ALL {
            let mut labels = HistoryLabels::new(lang);
            let tips = HistoryTips::new(lang);
            for (tip, msg) in [
                (tips.select, Msg::HistorySelectItem),
                (tips.reopen, Msg::HistoryReopen),
                (tips.play, Msg::HistoryPlay),
                (tips.copy, Msg::Copy),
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
                            assert_eq!(labels.plain(&tip, name), expected);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_tip_without_a_reusable_prefix_uses_the_full_template() {
        for lang in Language::ALL {
            let mut labels = HistoryLabels::new(lang);
            let tip = HistoryTip { text: Msg::HistoryReopen.text(lang), prefix: None };
            let expected = format_args_into(Msg::HistoryItemAction.text(lang), &[&tip.text, &"畫面-{1}.png"]);
            assert_eq!(labels.plain(&tip, "畫面-{1}.png"), expected);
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
                let tips = HistoryTips::new(lang);
                let action = if msg == Msg::HistoryPlay { &tips.play } else { &tips.reopen };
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
