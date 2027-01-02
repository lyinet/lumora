//! Keep each decision local until the entire queue has been reviewed.
use super::*;
use lumora_core::history::ocr_replace::ReplacePlan;
use lumora_core::history::ocr_review::{Decision, ReviewQueue, Word};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn};

enum Choice {
    Confirm(String),
    Ignore,
    AcceptRemaining,
}

fn context(word: &Word<'_>) -> String {
    let clean = |c: char| if c.is_whitespace() || c.is_control() { ' ' } else { c };
    let before: Vec<_> = word.before.chars().rev().take(32).collect();
    let before: String = before.into_iter().rev().map(clean).collect();
    let after: String = word.after.chars().take(32).map(clean).collect();
    let mut value: String = word.value.chars().take(64).collect();
    if value.len() < word.value.len() {
        value.push('…');
    }
    format!("{before}【{value}】{after}")
}

pub fn review(mtm: MainThreadMarker, mut queue: ReviewQueue) -> Option<ReplacePlan> {
    let name = queue.source().file_name_lossy().replace(char::is_control, " ");
    let mut error = None;
    while let Some(word) = queue.current() {
        let p = queue.progress();
        let progress = trf(Msg::HistoryReviewProgress, &[&name, &p.done(), &p.total]);
        let reason = match word.confidence {
            Some(score) => trf(Msg::HistoryReviewScore, &[&format!("{:.1}", score * 100.)]),
            None => tr(Msg::HistoryReviewRule).to_owned(),
        };
        let mut details = format!("{reason}\n\n{}\n\n{}", context(&word), tr(Msg::HistoryReviewHelp));
        if let Some(key) = error {
            details.push_str("\n\n");
            details.push_str(tr(key));
        }
        let decision = match edit(mtm, &progress, &details, word.value)? {
            Choice::Confirm(value) if value == word.value => Decision::Confirm,
            Choice::Confirm(value) => Decision::Correct(value),
            Choice::Ignore => Decision::Ignore,
            Choice::AcceptRemaining => Decision::AcceptRemaining,
        };
        error = queue.decide(decision).err();
    }

    let p = queue.progress();
    let summary = trf(Msg::HistoryReviewSummary, &[&p.total, &p.confirmed, &p.corrected, &p.ignored]);
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&summary));
    let Some(plan) = queue.into_plan() else {
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryStatsClose)));
        alert.runModal();
        return None;
    };
    alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryReviewSave)));
    super::duplicates::list(mtm, &alert, &super::ocr_replace::lines(&plan));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryOcrReplaceApply)));
    (alert.runModal() == NSAlertSecondButtonReturn).then_some(plan)
}

fn edit(mtm: MainThreadMarker, progress: &str, details: &str, word: &str) -> Option<Choice> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(progress));
    alert.setInformativeText(&NSString::from_str(details));
    let field = NSTextField::textFieldWithString(&NSString::from_str(word), mtm);
    field.setFrame(cg_rect(Rect::new(0., 0., 484., 28.)));
    field.setUsesSingleLineMode(true);
    field.setDrawsBackground(true);
    field.setBackgroundColor(Some(&NSColor::systemYellowColor().colorWithAlphaComponent(0.22)));
    field.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistoryReviewWord))));
    alert.setAccessoryView(Some(&field));
    alert.window().setInitialFirstResponder(Some(&field));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryReviewConfirm)));
    for key in [Msg::HistoryReviewIgnore, Msg::HistoryReviewAccept] {
        alert.addButtonWithTitle(&NSString::from_str(tr(key))).setKeyEquivalent(&NSString::new());
    }
    alert
        .addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)))
        .setKeyEquivalent(&NSString::from_str("\u{1b}"));
    let result = alert.runModal();
    if result == NSAlertFirstButtonReturn && alert.window().makeFirstResponder(None) {
        Some(Choice::Confirm(field.stringValue().to_string()))
    } else if result == NSAlertSecondButtonReturn {
        Some(Choice::Ignore)
    } else if result == NSAlertThirdButtonReturn {
        Some(Choice::AcceptRemaining)
    } else {
        None
    }
}
