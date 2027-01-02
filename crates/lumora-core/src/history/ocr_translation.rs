//! Offline OCR comparison. Match only the original line, never the output
//! of another replacement. No recognition, network or AI provider is used.
mod dictionary;
pub mod glossary;
#[cfg(test)]
mod tests;

use super::{browse::indexed_text, HistoryItem, Msg, OCR_TEXT_MAX_CHARS};
use crate::i18n::Language;
use glossary::Glossary;
use std::cmp::Reverse;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    ToChinese,
    ToEnglish,
}

impl Direction {
    pub fn reverse(self) -> Self {
        match self {
            Self::ToChinese => Self::ToEnglish,
            Self::ToEnglish => Self::ToChinese,
        }
    }

    fn suggested(text: &str) -> Self {
        // Ignore numbering and indentation before the first word.
        match text.chars().find(|c| c.is_alphabetic()) {
            Some(c) if han(c) => Self::ToEnglish,
            _ => Self::ToChinese,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Row {
    pub original: String,
    pub translated: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Translation {
    pub direction: Direction,
    rows: Vec<Row>,
}

impl Translation {
    pub fn from_item(
        item: &HistoryItem,
        direction: Option<Direction>,
        lang: Language,
        glossary: &Glossary,
    ) -> Result<Self, Msg> {
        let text = indexed_text(item).ok_or(Msg::HistoryTranslateEmpty)?;
        let direction = direction.unwrap_or_else(|| Direction::suggested(text));
        Self::translate(text, direction, lang, glossary)
    }

    fn translate(text: &str, direction: Direction, lang: Language, glossary: &Glossary) -> Result<Self, Msg> {
        if text.chars().count() > OCR_TEXT_MAX_CHARS {
            return Err(Msg::HistoryTranslateLarge);
        }
        let translator = Translator::new(direction, lang, glossary);
        let mut rows = Vec::new();
        let mut remaining = 1024 * 1024;
        // Keep blank lines, including a final one. Normalize only the
        // separators so a mixed CR, LF and CRLF input has stable row numbers.
        for line in text.replace("\r\n", "\n").split(['\r', '\n', '\u{85}', '\u{2028}', '\u{2029}']) {
            let translated = translator.line(line);
            if translated.len() > remaining {
                return Err(Msg::HistoryTranslateLarge);
            }
            remaining -= translated.len();
            rows.push(Row { original: line.to_owned(), translated });
        }
        Ok(Self { direction, rows })
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn copy_line(&self, index: usize) -> Option<&str> {
        let text = self.rows.get(index)?.translated.as_str();
        (!text.trim().is_empty()).then_some(text)
    }

    pub fn copy_all(&self) -> String {
        self.rows.iter().map(|row| row.translated.as_str()).collect::<Vec<_>>().join("\n")
    }
}

fn han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}')
}

fn word(c: char) -> bool {
    c == '_' || (c.is_alphanumeric() && !han(c))
}

// A phrase ending in "name" must not consume the start of name.txt.
fn continues_word(suffix: &str) -> bool {
    suffix.starts_with(word) || suffix.strip_prefix(['.', '@', '/']).is_some_and(|rest| rest.starts_with(word))
}

#[derive(Default)]
struct Lexicon<'a>(HashMap<char, Vec<(&'a str, &'a str)>>);

impl<'a> Lexicon<'a> {
    fn add(&mut self, from: &'a str, to: &'a str) {
        let first = from.chars().next().unwrap().to_ascii_lowercase();
        self.0.entry(first).or_default().push((from, to));
    }

    fn longest_first(&mut self) {
        for entries in self.0.values_mut() {
            entries.sort_by_key(|(from, _)| Reverse(from.len()));
        }
    }

    fn matches<'b>(&'b self, text: &'b str, start: usize) -> impl Iterator<Item = (usize, &'a str)> + 'b {
        let rest = &text[start..];
        let first = rest.chars().next().unwrap();
        let boundary = !word(first) || !text[..start].ends_with(word);
        self.0.get(&first.to_ascii_lowercase()).into_iter().flatten().filter_map(move |&(from, to)| {
            let len = from.len();
            if boundary
                && rest.get(..len)?.eq_ignore_ascii_case(from)
                && !(from.ends_with(word) && continues_word(&rest[len..]))
            {
                Some((len, to))
            } else {
                None
            }
        })
    }
}

struct Translator<'a> {
    direction: Direction,
    builtins: Lexicon<'static>,
    custom: Lexicon<'a>,
}

impl<'a> Translator<'a> {
    fn new(direction: Direction, lang: Language, glossary: &'a Glossary) -> Self {
        let mut builtins = Lexicon::default();
        let mut custom = Lexicon::default();
        for &(en, simplified, traditional) in dictionary::TERMS {
            let zh = if lang == Language::ZhHant { traditional } else { simplified };
            match direction {
                Direction::ToChinese => builtins.add(en, zh),
                Direction::ToEnglish => builtins.add(zh, en),
            }
        }
        // Both scripts are accepted. Resolve ambiguous words such as 文件
        // using the interface's preferred script first.
        if direction == Direction::ToEnglish {
            for &(en, simplified, traditional) in dictionary::TERMS {
                if simplified != traditional {
                    builtins.add(if lang == Language::ZhHant { simplified } else { traditional }, en);
                }
            }
        }
        for (en, zh) in &glossary.terms {
            match direction {
                Direction::ToChinese => custom.add(en, zh),
                Direction::ToEnglish => custom.add(zh, en),
            }
        }
        custom.longest_first();
        builtins.longest_first();
        Self { direction, builtins, custom }
    }

    fn lookup(&self, line: &str, at: usize) -> Option<(usize, &str)> {
        self.custom.matches(line, at).next().or_else(|| {
            self.builtins.matches(line, at).find(|&(len, _)| {
                // A longer built-in phrase must not swallow a custom term
                // starting inside it (e.g. "name" inside "file name").
                self.custom.0.is_empty()
                    || !line[at..at + len]
                        .char_indices()
                        .skip(1)
                        .any(|(offset, _)| self.custom.matches(line, at + offset).next().is_some())
            })
        })
    }

    fn line(&self, line: &str) -> String {
        let mut out = String::with_capacity(line.len());
        let mut at = 0;
        let mut last_match = None;
        while at < line.len() {
            let rest = &line[at..];
            let first = rest.chars().next().unwrap();
            // Keep addresses, URL paths and file names intact even when
            // components happen to be dictionary words.
            if first.is_ascii_alphanumeric() && !line[..at].ends_with(word) {
                // HTTP links can contain Unicode paths, queries and fragments.
                // Stop at surrounding prose delimiters, not the first Han character.
                let web = ["https://", "http://"]
                    .iter()
                    .any(|scheme| rest.get(..scheme.len()).is_some_and(|s| s.eq_ignore_ascii_case(scheme)));
                let token = rest
                    .split(|c: char| {
                        if web {
                            c.is_whitespace()
                                || c.is_control()
                                || "()[]<>,;，。；！？、（）【】《》「」『』“”".contains(c)
                        } else {
                            !c.is_ascii_graphic() || "()[]<>,;".contains(c)
                        }
                    })
                    .next()
                    .unwrap();
                let bare = token.trim_end_matches(['.', '!', '?']);
                // An explicit glossary entry for the entire identifier
                // (e.g. Node.js) takes precedence over this protection.
                if bare.contains(['@', '.', '/'])
                    && !self.custom.matches(line, at).next().is_some_and(|(n, _)| n >= bare.len())
                {
                    out.push_str(token);
                    at += token.len();
                    continue;
                }
            }
            if let Some((len, to)) = self.lookup(line, at) {
                // Join Chinese words across a single word space. Keep tabs,
                // indentation and layout spaces intact. Split adjacent Han
                // matches when producing English.
                match self.direction {
                    Direction::ToChinese
                        if last_match == at.checked_sub(1)
                            && at > 0
                            && line[..at].ends_with(' ')
                            && to.starts_with(han)
                            && out.strip_suffix(' ').is_some_and(|s| s.ends_with(han)) =>
                    {
                        out.pop();
                    }
                    Direction::ToEnglish if last_match == Some(at) && out.ends_with(word) && to.starts_with(word) => {
                        out.push(' ');
                    }
                    _ => {}
                }
                out.push_str(to);
                at += len;
                last_match = Some(at);
            } else {
                out.push(first);
                at += first.len_utf8();
            }
        }
        out
    }
}
