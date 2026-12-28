//! Reuse one string while AppKit copies a batch of Capture History labels.
use lumora_core::i18n::{format_args_into, Language, Msg};

pub(crate) struct HistoryLabels {
    language: Language,
    // Indexed by selection state. A single key press needs just one template.
    parts: [Option<(&'static str, &'static str)>; 2],
    text: String,
}

impl HistoryLabels {
    pub(crate) fn new(language: Language) -> Self {
        Self { language, parts: [None; 2], text: String::new() }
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
            for msg in [
                Msg::HistorySelectItem,
                Msg::HistoryReopen,
                Msg::HistoryPlay,
                Msg::Copy,
                Msg::ShareLocal,
                Msg::HistoryShowInFinder,
                Msg::HistoryTrim,
                Msg::HistoryMoveToTrash,
            ] {
                let action = msg.text(lang);
                for name in ["截圖 {0}, {1} 📸.png", "A�.mp4", "", "x"] {
                    for selected in [false, true, false] {
                        let key = if selected { Msg::HistoryItemSelected } else { Msg::HistoryItemAction };
                        let expected = format_args_into(key.text(lang), &[&action, &name]);
                        assert_eq!(labels.action(action, name, selected), expected);
                    }
                }
            }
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
}
