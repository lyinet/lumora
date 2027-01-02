//! Rule management is independent of the confirmation for a history edit.
use super::*;
use lumora_core::history::tag_rules::{
    Batch, Invalid, Plan, Row, Rule, Rules, State as RowState, MAX_RULES, MAX_TAG, MAX_TEXT,
};
use std::path::Path;

mod dialog;

pub use super::batch_templates::Choice;
pub use dialog::{confirm, review};

enum Command {
    Edit(usize),
    Preview,
    Close,
}

enum Edit {
    Save(Rule),
    Delete,
    Cancel,
}

fn status_label(status: HistoryTagStatus) -> Msg {
    match status {
        HistoryTagStatus::All => Msg::HistoryFilterAll,
        HistoryTagStatus::Tagged => Msg::TagRulesTagged,
        HistoryTagStatus::Untagged => Msg::HistoryUntagged,
    }
}

fn description(rule: &Rule) -> String {
    let mut parts = vec![tr(status_label(rule.status)).to_owned()];
    for (label, text) in [(Msg::TagRulesOcr, &rule.ocr), (Msg::TagRulesTitle, &rule.title)] {
        if !text.is_empty() {
            parts.push(format!("{} “{text}”", tr(label)));
        }
    }
    format!("{} → {}", parts.join(" · "), rule.tag)
}

pub fn manage(mtm: MainThreadMarker, path: &Path) -> Result<Option<Rules>, Msg> {
    let mut rules = Rules::load(path).map_err(|_| Msg::TagRulesFileError)?;
    let mut selected = 0;
    loop {
        let slot = match dialog::choose(mtm, &rules, selected) {
            Command::Close => return Ok(None),
            Command::Preview => return Ok((!rules.entries().is_empty()).then_some(rules)),
            Command::Edit(slot) => slot,
        };
        let existing = rules.entries().get(slot);
        let mut draft = existing.cloned().unwrap_or_default();
        let mut error = None;
        let mut updated = rules.clone();
        loop {
            match dialog::edit(mtm, &draft, existing.is_some(), error) {
                Edit::Cancel => break,
                Edit::Delete => {
                    if !existing.is_some_and(|rule| dialog::delete(mtm, rule)) {
                        continue;
                    }
                    updated.remove(slot);
                }
                Edit::Save(input) => {
                    draft = input;
                    if let Err(reason) = updated.put(slot, draft.clone()) {
                        error = Some(match reason {
                            Invalid::Fields => Msg::TagRulesInvalid,
                            Invalid::Duplicate => Msg::TagRulesDuplicate,
                            Invalid::Limit => Msg::TagRulesLimit,
                        });
                        continue;
                    }
                }
            }
            updated.save(path, &rules).map_err(|_| Msg::TagRulesFileError)?;
            break;
        }
        rules = updated;
        selected = slot.min(rules.entries().len().saturating_sub(1));
    }
}

fn tag_list(row: &Row) -> String {
    row.added().iter().map(|s| format!("“{s}”")).collect::<Vec<_>>().join(" · ")
}

fn lines(index: usize, row: &Row) -> [String; 3] {
    let path = row.path().to_string_lossy().replace(char::is_control, " ");
    let state = match row.state() {
        RowState::Favorite => Msg::TagRulesFavorite,
        RowState::Tagged => Msg::TagRulesProtected,
        RowState::Unchanged => Msg::TagRulesSame,
        RowState::Unavailable => Msg::TagRulesMissing,
        RowState::Ready => Msg::HistoryUntagged,
    };
    let tags = if row.selectable() { trf(Msg::TagRulesNew, &[&tag_list(row)]) } else { String::new() };
    [format!("{}. {path}", index + 1), tr(state).to_owned(), tags]
}

fn summary(batch: &Batch) -> (String, Vec<String>) {
    let msg = if batch.undoing() { Msg::TagRulesUndoConfirm } else { Msg::TagRulesConfirm };
    let lines = batch
        .rows()
        .iter()
        .map(|row| {
            let path = row.path().to_string_lossy().replace(char::is_control, " ");
            format!("{path} · {}", tag_list(row))
        })
        .collect();
    (trf(msg, &[&batch.rows().len()]), lines)
}
