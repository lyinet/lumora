//! Platform-independent panel state. Page and direction changes always
//! refer to the same immutable indexed text, including manual corrections.
mod dialog;

use super::*;
use lumora_core::history::ocr_translation::{
    glossary::{Error, Glossary, FILE_NAME, MAX_TERMS, MAX_TERM_CHARS},
    Direction, Translation,
};
use lumora_core::history::OCR_TEXT_MAX_CHARS;
use std::path::Path;

const PAGE_ROWS: usize = 12;

#[derive(Clone, Copy)]
enum Action {
    Close,
    Switch,
    Glossary,
    Previous,
    Next,
    Line(usize),
    All,
}

pub struct CopyRequest {
    pub text: String,
    pub line: Option<usize>,
}

pub struct Panel {
    lang: Language,
    path: Option<PathBuf>,
    glossary: Glossary,
    translation: Translation,
    first: usize,
    copied: Option<usize>,
}

impl Panel {
    pub fn new(item: &HistoryItem, lang: Language, settings: Option<&Path>) -> Result<Self, Msg> {
        let mut path = settings.map(|p| p.with_file_name(FILE_NAME));
        let glossary = match path.as_deref().map(Glossary::load) {
            Some(Ok(terms)) => terms,
            _ => {
                // Leave an unreadable file untouched. Allow temporary
                // overrides and tell the user they will not be persisted.
                path = None;
                Glossary::default()
            }
        };
        let translation = Translation::from_item(item, None, lang, &glossary)?;
        Ok(Self { lang, path, glossary, translation, first: 0, copied: None })
    }

    pub fn copied(&mut self, index: usize) {
        self.copied = Some(index);
    }

    fn end(&self) -> usize {
        (self.first + PAGE_ROWS).min(self.translation.rows().len())
    }

    fn summary(&self, item: &HistoryItem) -> String {
        let mut details =
            vec![item.file_name_lossy().replace(char::is_control, " "), tr(Msg::HistoryTranslateOffline).to_owned()];
        if self.path.is_none() {
            details.push(tr(Msg::HistoryTranslateTemporary).into());
        }
        if item.ocr_text.as_ref().is_some_and(|s| s.chars().count() == OCR_TEXT_MAX_CHARS) {
            details.push(tr(Msg::HistoryTranslateLimit).into());
        }
        if let Some(i) = self.copied {
            details.push(trf(Msg::HistoryTranslateCopiedRow, &[&(i + 1)]));
        }
        details.join("\n")
    }

    pub fn review(&mut self, mtm: MainThreadMarker, item: &HistoryItem) -> Option<CopyRequest> {
        let mut warning = None;
        loop {
            let direction = match self.translation.direction {
                Direction::ToChinese => Msg::HistoryTranslateChinese,
                Direction::ToEnglish => Msg::HistoryTranslateEnglish,
            };
            let title = trf(Msg::HistoryTranslateTitle, &[&tr(direction)]);
            let mut summary = self.summary(item);
            if let Some(msg) = warning.take() {
                summary.push('\n');
                summary.push_str(tr(msg));
            }
            let action = dialog::show(mtm, self, &title, &summary);
            self.copied = None;
            match action {
                Action::Close => return None,
                Action::Switch => {
                    let next = self.translation.direction.reverse();
                    match Translation::from_item(item, Some(next), self.lang, &self.glossary) {
                        Ok(t) => self.translation = t,
                        Err(reason) => warning = Some(reason),
                    }
                }
                Action::Glossary => self.edit(mtm, item),
                Action::Previous => self.first = self.first.saturating_sub(PAGE_ROWS),
                Action::Next if self.end() < self.translation.rows().len() => self.first = self.end(),
                Action::Next => {}
                Action::Line(i) => {
                    if let Some(text) = self.translation.copy_line(i) {
                        return Some(CopyRequest { text: text.to_owned(), line: Some(i) });
                    }
                }
                Action::All => return Some(CopyRequest { text: self.translation.copy_all(), line: None }),
            }
        }
    }

    fn edit(&mut self, mtm: MainThreadMarker, item: &HistoryItem) {
        let mut draft = self.glossary.draft().to_owned();
        let mut warning: Option<String> = None;
        let (hint, button) = if self.path.is_some() {
            (Msg::HistoryTranslateLocal, Msg::Save)
        } else {
            (Msg::HistoryTranslateTemporary, Msg::HistoryTranslateApply)
        };
        loop {
            let mut details = format!("{}\n{}", tr(Msg::HistoryTranslateHelp), tr(hint));
            if let Some(problem) = warning.take() {
                details.push('\n');
                details.push_str(&problem);
            }
            let Some(text) = dialog::edit(mtm, &draft, &details, button) else { return };
            draft = text;
            let next = match Glossary::parse(draft.clone()) {
                Ok(next) => next,
                Err(err) => {
                    warning = Some(message(err));
                    continue;
                }
            };
            let direction = self.translation.direction;
            let translated = match Translation::from_item(item, Some(direction), self.lang, &next) {
                Ok(translated) => translated,
                Err(reason) => {
                    warning = Some(tr(reason).into());
                    continue;
                }
            };
            if let Some(path) = &self.path {
                if let Err(err) = next.save(path, &self.glossary) {
                    warning = Some(message(err));
                    continue;
                }
            }
            self.glossary = next;
            self.translation = translated;
            return;
        }
    }
}

fn message(err: Error) -> String {
    match err {
        Error::Invalid(i) => trf(Msg::HistoryTranslateInvalid, &[&i, &MAX_TERM_CHARS]),
        Error::Duplicate(i) => trf(Msg::HistoryTranslateDuplicate, &[&i]),
        Error::TooLarge => trf(Msg::HistoryTranslateFull, &[&MAX_TERMS]),
        Error::Save => tr(Msg::HistoryTranslateSaveFailed).into(),
        Error::Read | Error::Changed => tr(Msg::HistoryTranslateChanged).into(),
    }
}
