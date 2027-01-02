//! Each card has its own shortcuts. Project and tag editors run separately
//! so letters typed in a name cannot also act on a screenshot.
use super::*;
use lumora_core::format::{file_size, format_utc};
use lumora_core::history::inbox::{Choice, Error, Inbox};

mod dialog;

pub enum Response {
    Move,
    Save,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Project,
    Tag,
    Favorite,
    Archive,
    Skip,
    Undo,
    Save,
    Close,
}

const SHORTCUTS: [(Action, &str, Msg); 6] = [
    (Action::Project, "p", Msg::InboxProject),
    (Action::Tag, "t", Msg::InboxTag),
    (Action::Favorite, "f", Msg::InboxFavorite),
    (Action::Archive, "a", Msg::InboxArchive),
    (Action::Skip, "s", Msg::InboxSkip),
    (Action::Undo, "u", Msg::InboxUndo),
];

struct Card {
    title: String,
    progress: String,
    caption: Option<String>,
    can_undo: bool,
    can_save: bool,
    preview: bool,
}

impl Card {
    fn new(queue: &Inbox, preview: bool) -> Self {
        let title = if queue.total() == 0 {
            tr(Msg::InboxMenu).trim_end_matches('…').to_owned()
        } else if queue.current().is_none() {
            tr(Msg::InboxComplete).to_owned()
        } else {
            trf(Msg::InboxTitle, &[&(queue.reviewed() + 1), &queue.total()])
        };
        let progress =
            trf(Msg::InboxProgress, &[&queue.changed(), &queue.skipped(), &(queue.total() - queue.reviewed())]);
        let caption = queue.current().map(|shot| {
            let path = shot.path.to_string_lossy().replace(char::is_control, " ");
            format!("{}  ·  {}  ·  {path}", format_utc(shot.created_at), file_size(shot.size_bytes))
        });
        Self { title, progress, caption, can_undo: queue.reviewed() > 0, can_save: queue.changed() > 0, preview }
    }

    fn enabled(&self, action: Action) -> bool {
        match action {
            Action::Undo => self.can_undo,
            Action::Save => self.can_save,
            Action::Close => true,
            Action::Skip => self.caption.is_some(),
            _ => self.preview && self.caption.is_some(),
        }
    }
}

fn enter_name(mtm: MainThreadMarker, queue: &mut Inbox, project: bool) -> Result<bool, Error> {
    let (title, mut hint) =
        if project { (Msg::InboxProject, Msg::InboxProjectHelp) } else { (Msg::InboxTag, Msg::HistoryTagName) };
    let mut input = String::new();
    loop {
        let names = if project { queue.project_names() } else { queue.tag_names() };
        let Some(name) = dialog::name(mtm, title, hint, &names, &input) else { return Ok(false) };
        input = name;
        match queue.advance(if project { Choice::Project(&input) } else { Choice::Tag(&input) }) {
            Ok(()) => return Ok(true),
            Err(Error::ProjectName) => hint = Msg::ProjectNameHint,
            Err(Error::ArchivedProject) => hint = Msg::ProjectReadOnly,
            Err(Error::Tag) => hint = Msg::InboxTagHelp,
            Err(error) => return Err(error),
        }
    }
}

/// Reuse the decoded image on validation errors and cancelled subdialogs.
/// A Move asks the app to load the next (or previous) card off main.
pub fn review(mtm: MainThreadMarker, queue: &mut Inbox, image: Option<&dialog::Image>) -> Result<Response, Error> {
    let card = Card::new(queue, image.is_some());
    loop {
        let action = dialog::show(mtm, &card, image);
        if !card.enabled(action) {
            continue;
        }
        match action {
            Action::Close => {
                if !card.can_save || dialog::discard(mtm) {
                    return Ok(Response::Close);
                }
                continue;
            }
            Action::Save => return Ok(Response::Save),
            Action::Undo => {
                queue.undo();
            }
            Action::Project | Action::Tag => {
                if !enter_name(mtm, queue, action == Action::Project)? {
                    continue;
                }
            }
            Action::Favorite => queue.advance(Choice::Favorite)?,
            Action::Archive => queue.advance(Choice::Archive)?,
            Action::Skip => queue.advance(Choice::Skip)?,
        }
        return Ok(Response::Move);
    }
}
