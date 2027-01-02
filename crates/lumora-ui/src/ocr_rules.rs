//! One rules table and one review flow for all plain-text OCR copies.
use std::borrow::Cow;
use std::fmt::Write;
use std::path::Path;

use lumora_core::i18n::{tr, trf, Msg};
use lumora_core::ocr_rules::{differences, Error, Rules, FILE_NAME, MAX_FIELD_CHARS, MAX_RULES};
use objc2::MainThreadMarker;

mod dialog;

#[derive(Clone, Copy)]
enum Edit {
    Cancel,
    Add,
    Move(usize, usize),
    Delete(usize),
    Save,
}

enum Choice {
    Original,
    Corrected,
    Cancel,
}

fn message(error: Error) -> String {
    match error {
        Error::Invalid(i) => trf(Msg::OcrRulesInvalid, &[&i, &MAX_FIELD_CHARS]),
        Error::Duplicate(a, b) => trf(Msg::OcrRulesDuplicate, &[&a, &b]),
        Error::TooMany => trf(Msg::OcrRulesFull, &[&MAX_RULES]),
        Error::Unreadable => tr(Msg::OcrRulesReadFailed).into(),
        Error::Save => tr(Msg::OcrRulesSaveFailed).into(),
        Error::Changed => tr(Msg::OcrRulesChanged).into(),
        Error::TooLarge => tr(Msg::OcrRulesTooLarge).into(),
    }
}

pub fn edit(mtm: MainThreadMarker, settings: Option<&Path>) {
    let Some(path) = settings.map(|p| p.with_file_name(FILE_NAME)) else {
        return dialog::error(mtm, &message(Error::Save));
    };
    let previous = match Rules::load(&path) {
        Ok(rules) => rules,
        Err(e) => return dialog::error(mtm, &message(e)),
    };
    let mut draft = previous.draft();
    let mut focus = 0;
    let mut warning = None;
    loop {
        let action = dialog::table(mtm, &mut draft, focus, warning.take().as_deref());
        match action {
            Edit::Cancel => return,
            Edit::Add => match draft.add() {
                Ok(i) => focus = i,
                Err(e) => warning = Some(message(e)),
            },
            Edit::Move(from, to) => {
                draft.move_to(from, to);
                focus = to;
            }
            Edit::Delete(i) => {
                draft.remove(i);
                focus = i.min(draft.0.len().saturating_sub(1));
            }
            Edit::Save => match draft.validate().and_then(|rules| rules.save(&path, &previous)) {
                Ok(()) => return,
                Err(e @ (Error::Unreadable | Error::Changed)) => return dialog::error(mtm, &message(e)),
                Err(e) => {
                    if let Error::Invalid(i) | Error::Duplicate(_, i) = e {
                        focus = i - 1;
                    }
                    warning = Some(message(e));
                }
            },
        }
    }
}

/// Do not hold a RefCell borrow or an index lock while running a modal
/// dialog. The caller must also recheck any request-specific guard.
pub fn choose<'a>(mtm: MainThreadMarker, settings: Option<&Path>, original: &'a str) -> Option<Cow<'a, str>> {
    if original.trim().is_empty() {
        return None;
    }
    let Some(path) = settings.map(|p| p.with_file_name(FILE_NAME)) else {
        return Some(Cow::Borrowed(original));
    };
    let result = match Rules::load(&path) {
        Ok(rules) if !rules.active() => return Some(Cow::Borrowed(original)),
        Ok(rules) => rules.preview(original),
        Err(e) => Err(e),
    };
    let mut diff = String::new();
    let (summary, corrected) = match result {
        Ok(preview) => {
            let mut summary =
                trf(Msg::OcrRulesCounts, &[&preview.matched_rules, &preview.replacements, &preview.changed_lines]);
            summary.push('\n');
            if preview.changed_lines == 0 {
                summary.push_str(tr(Msg::OcrRulesUnchanged));
            } else {
                summary.push_str(tr(Msg::OcrRulesLegend));
                for (n, old, new) in differences(original, &preview.text) {
                    let _ = writeln!(diff, "− {n}  {old}\n+ {n}  {new}\n");
                }
                if !preview.can_apply() {
                    summary.push('\n');
                    summary.push_str(tr(Msg::OcrRulesBlank));
                }
            }
            (summary, preview.can_apply().then_some(preview.text))
        }
        Err(e) => (message(e), None),
    };
    let stamp = lumora_capture::clipboard::change_count();
    let choice = dialog::review(mtm, &summary, &diff, corrected.is_some());
    if lumora_capture::clipboard::change_count() != stamp {
        return None;
    }
    match choice {
        Choice::Original => Some(Cow::Borrowed(original)),
        Choice::Corrected => corrected,
        Choice::Cancel => None,
    }
}
