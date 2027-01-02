//! Group navigation and checkbox state survive page changes. Selecting
//! findings only builds a queue, each mutation needs its own confirmation.
use super::*;
use lumora_core::format::file_size;
use lumora_core::history::audit::{Action, Issue, Kind, Queue, Receipt, Report, LARGE_MIB};
use std::path::Path;

mod dialog;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Navigate {
    Group(Kind),
    Next,
    Previous,
    Review,
    Close,
}

pub enum Decision {
    Apply(String),
    Skip,
    Stop,
}

fn group_name(kind: Kind) -> &'static str {
    tr(match kind {
        Kind::Broken => Msg::AuditBroken,
        Kind::Untagged => Msg::AuditUntagged,
        Kind::Duplicate => Msg::AuditDuplicate,
        Kind::Large => Msg::AuditLarge,
    })
}

fn action_name(action: Action) -> &'static str {
    tr(match action {
        Action::ForgetMissing => Msg::HistoryIntegrityRemove,
        Action::UnlinkDocument => Msg::HistoryIntegrityUnlink,
        Action::AddTag => Msg::HistoryAddTag,
        Action::Archive => Msg::InboxArchive,
        Action::Unavailable => Msg::AuditUnavailable,
        Action::Protected => Msg::AuditProtected,
    })
}

fn display(path: &Path) -> String {
    path.to_string_lossy().replace(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'), " ")
}

fn lines(issue: &Issue) -> [String; 2] {
    let mut detail = action_name(issue.action()).to_owned();
    if let Some(size) = issue.size() {
        detail.push_str(&format!("  ·  {}", file_size(size)));
    }
    if let Some(keep) = issue.keeper() {
        detail.push_str("  ·  ");
        detail.push_str(&trf(Msg::AuditKeep, &[&display(&keep.path)]));
    } else if issue.kind() == Kind::Broken {
        if let Some(path) = &issue.item().document {
            detail.push_str("  ·  ");
            detail.push_str(&trf(Msg::AuditLink, &[&display(path)]));
        }
    }
    [display(&issue.item().path), detail]
}

struct Page<'a> {
    title: String,
    summary: String,
    groups: [String; 4],
    active: Kind,
    start: usize,
    rows: &'a [Issue],
    previous: bool,
    next: bool,
}

fn page(report: &Report, active: Kind, offset: usize, empty_queue: bool) -> Page<'_> {
    let first: usize = Kind::ALL.into_iter().take_while(|k| *k != active).map(|k| report.count(k)).sum();
    let count = report.count(active);
    let end = (offset + Report::PAGE).min(count);
    let start = first + offset;
    let groups = Kind::ALL.map(|k| format!("{}  ·  {}", group_name(k), report.count(k)));
    let mut summary = vec![
        trf(Msg::AuditTotals, &[&report.scanned, &report.rows().len()]),
        format!("{}  ·  {}", group_name(Kind::Duplicate),
            trf(Msg::AuditGroups, &[&report.duplicate_sets, &report.count(Kind::Duplicate)])),
        format!("{}  ·  {}", group_name(Kind::Large),
            trf(Msg::AuditVolume, &[&report.count(Kind::Large), &LARGE_MIB, &file_size(report.large_bytes)])),
    ];
    let mut title = tr(Msg::AuditTitle).to_owned();
    if count != 0 {
        title.push_str(&format!("  ·  {}", group_name(active)));
        summary.push(trf(Msg::AuditPage, &[&(offset + 1), &end, &count]));
        summary.push(tr(if empty_queue { Msg::AuditNone } else { Msg::AuditHelp }).into());
    } else {
        summary.push(tr(Msg::AuditEmpty).into());
    }
    Page {
        title,
        summary: summary.join("\n"),
        groups,
        active,
        start,
        rows: &report.rows()[start..first + end],
        previous: offset > 0,
        next: end < count,
    }
}

pub fn review(mtm: MainThreadMarker, mut report: Report) -> Option<Queue> {
    let mut active = Kind::ALL.into_iter().find(|&k| report.count(k) > 0).unwrap_or(Kind::Broken);
    let mut offset = 0;
    let mut empty_queue = false;
    loop {
        let view = page(&report, active, offset, empty_queue);
        let mut checks = view.rows.iter().map(Issue::queued).collect::<Vec<_>>();
        let choice = dialog::show(mtm, &view, &mut checks, &report);
        let (start, next, previous) = (view.start, view.next, view.previous);
        for (i, checked) in checks.into_iter().enumerate() {
            report.set_queued(start + i, checked);
        }
        empty_queue = false;
        match choice {
            Navigate::Group(kind) if report.count(kind) > 0 => {
                active = kind;
                offset = 0;
            }
            Navigate::Next if next => offset += Report::PAGE,
            Navigate::Previous if previous => offset -= Report::PAGE,
            Navigate::Review if report.queued_count() > 0 => return Some(report.queue()),
            Navigate::Review => empty_queue = true,
            _ => return None,
        }
    }
}

pub fn progress(queue: &Queue) -> String {
    trf(Msg::AuditProgress, &[&queue.remaining(), &queue.applied(), &queue.skipped()])
}

pub fn step(mtm: MainThreadMarker, queue: &Queue, error: Option<Msg>) -> Decision {
    let Some(issue) = queue.next_issue() else { return Decision::Stop };
    let tag = issue.action() == Action::AddTag;
    let title = format!("{}  ·  {}", group_name(issue.kind()), action_name(issue.action()));
    let mut detail = format!("{}\n{}\n\n{}", progress(queue), lines(issue).join("\n"), tr(Msg::AuditScope));
    if let Some(key) = error {
        detail = format!("{}\n\n{detail}", tr(key));
    }
    let mut draft = String::new();
    loop {
        match dialog::step(mtm, &title, &detail, tag.then_some(draft.as_str())) {
            Decision::Apply(input) if tag && lumora_core::history::tag_name(&input).is_err() => {
                draft = input;
                detail = format!("{}\n\n{}", lines(issue).join("\n"), tr(Msg::InboxTagHelp));
            }
            decision => return decision,
        }
    }
}

pub fn confirm_undo(mtm: MainThreadMarker, receipt: &Receipt) -> bool {
    let issue = receipt.issue();
    let summary = format!("{}\n{}\n\n{}", group_name(issue.kind()), lines(issue).join("\n"), tr(Msg::AuditUndoConfirm));
    dialog::undo(mtm, &summary)
}
