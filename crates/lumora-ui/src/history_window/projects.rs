//! The picker is sorted for display. Keep the active project by its stable ID
//! while edits move it between pinned, active and archived groups.
use super::*;
use lumora_core::format::{file_size, format_utc};
use lumora_core::history::projects::{Error, Project, Workspace};

mod dialog;

#[derive(Clone, Copy)]
enum Action {
    Choose(usize),
    New,
    Rename,
    Pin,
    Archive,
    Add,
    Remove,
    Delete,
    Save,
    Cancel,
}

struct Page {
    names: Vec<String>,
    active: usize,
    summary: String,
    members: String,
    selection: String,
    can_add: bool,
    can_remove: bool,
    pinned: bool,
    archived: bool,
    changed: bool,
}

fn page(workspace: &Workspace, ordered: &[&Project], active: usize) -> Page {
    let names = ordered
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let name = if p.archived {
                trf(Msg::ProjectArchived, &[&p.name])
            } else if p.pinned {
                trf(Msg::ProjectPinned, &[&p.name])
            } else {
                p.name.clone()
            };
            // AppKit merges duplicate titles, including names resembling a status.
            format!("{}. {name}", i + 1)
        })
        .collect();
    let current = ordered.get(active);
    let archived = current.is_some_and(|p| p.archived);
    let mut result = Page {
        names,
        active,
        summary: tr(Msg::ProjectNone).to_owned(),
        members: String::new(),
        selection: if archived {
            tr(Msg::ProjectReadOnly).to_owned()
        } else {
            trf(Msg::ProjectChecked, &[&workspace.checked()])
        },
        can_add: false,
        can_remove: false,
        pinned: current.is_some_and(|p| p.pinned),
        archived,
        changed: workspace.changed(),
    };
    if let Some(view) = current.and_then(|p| workspace.view(p.id).ok()) {
        result.can_add = view.can_add;
        result.can_remove = view.can_remove;
        result.summary = trf(Msg::ProjectSummary, &[&view.members.len(), &file_size(view.total_bytes)]);
        result.members = if view.members.is_empty() {
            tr(Msg::ProjectEmpty).to_owned()
        } else {
            view.members
                .iter()
                .map(|row| {
                    let mark = if row.checked { "✓ " } else { "" };
                    let path = row.path.to_string_lossy().replace(char::is_control, " ");
                    format!("{mark}{}  ·  {}  ·  {path}", format_utc(row.created_at), file_size(row.size_bytes))
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        };
    }
    result
}

fn edit_name(mtm: MainThreadMarker, workspace: &mut Workspace, initial: Option<&Project>) -> Option<u64> {
    let mut text = initial.map(|p| p.name.clone()).unwrap_or_default();
    let mut hint = Msg::ProjectNameHint;
    loop {
        text = dialog::name(mtm, &text, hint)?;
        match workspace.name(initial.map(|p| p.id), &text) {
            Ok(id) => return Some(id),
            Err(Error::Duplicate) => hint = Msg::ProjectDuplicate,
            Err(Error::Name) => hint = Msg::ProjectNameHint,
            Err(_) => return None,
        }
    }
}

/// Changes are staged across project switches. Only an explicit Save publishes
/// the entire session. Cancel also discards confirmed deletions.
pub fn review(mtm: MainThreadMarker, workspace: &mut Workspace) -> bool {
    let mut selected = None;
    loop {
        let ordered = workspace.ordered();
        let active = ordered.iter().position(|p| Some(p.id) == selected).unwrap_or(0);
        let current = ordered.get(active).copied().cloned();
        selected = current.as_ref().map(|p| p.id);
        let action = dialog::show(mtm, &page(workspace, &ordered, active));
        match action {
            Action::Cancel => return false,
            Action::Save => return workspace.changed(),
            Action::Choose(i) => selected = ordered.get(i).map(|p| p.id).or(selected),
            Action::New => selected = edit_name(mtm, workspace, None).or(selected),
            _ => {
                let Some(p) = current else { continue };
                let result = match action {
                    Action::Rename => {
                        edit_name(mtm, workspace, Some(&p));
                        continue;
                    }
                    Action::Pin => workspace.pin(p.id, !p.pinned),
                    Action::Archive => workspace.archive(p.id, !p.archived),
                    Action::Add | Action::Remove => workspace.set_membership(p.id, matches!(action, Action::Add)),
                    Action::Delete if dialog::confirm(mtm, &trf(Msg::ProjectDeleteTitle, &[&p.name])) => {
                        workspace.delete(p.id)
                    }
                    _ => continue,
                };
                if result.is_err() {
                    return false;
                }
            }
        }
    }
}
