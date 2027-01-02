//! Keep the menu usable with no captures, no matches, or a damaged rule file.
mod dialog;

use super::*;
use lumora_core::history::albums::{AlbumDraft, AlbumError, SmartAlbums};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Leave,
    New,
    Edit,
    Delete,
    Reload,
    Open(usize),
}

fn message(error: AlbumError) -> Msg {
    match error {
        AlbumError::Name => Msg::HistoryAlbumInvalidName,
        AlbumError::Duplicate => Msg::HistoryAlbumDuplicate,
        AlbumError::Empty => Msg::HistoryAlbumNoRules,
        AlbumError::Field => Msg::HistoryAlbumInvalidField,
        AlbumError::Date => Msg::HistoryAlbumInvalidDate,
        AlbumError::Reversed => Msg::HistoryAlbumReversed,
        AlbumError::Full => Msg::HistoryAlbumFull,
        AlbumError::Conflict => Msg::HistoryAlbumConflict,
        AlbumError::Load => Msg::HistoryAlbumLoadFailed,
        AlbumError::Save => Msg::HistoryAlbumSaveFailed,
    }
}

impl HistoryWindow {
    pub fn set_album_path(&self, path: PathBuf) {
        match SmartAlbums::load(&path) {
            Ok(book) => {
                self.state.album_unavailable.set(false);
                self.state.search.borrow_mut().set_albums(book, None);
            }
            Err(_) => self.state.album_unavailable.set(true),
        }
        self.state.album_path.replace(Some(path));
        self.state.configure_albums(&self.state.search.borrow());
    }
}

impl State {
    fn album_choices(&self, search: &HistorySearch) -> Vec<(Command, String)> {
        let label = |action, key| (action, tr(key).to_owned());
        let reload = label(Command::Reload, Msg::HistoryAlbumReload);
        if self.album_unavailable.get() {
            return vec![label(Command::Leave, Msg::HistoryAlbumUnavailable), reload];
        }
        let active = search.active_album();
        let title = if active.is_some() {
            Msg::HistoryAlbumLeave
        } else if search.album_counts().is_empty() {
            Msg::HistoryAlbumsEmpty
        } else {
            Msg::HistoryAlbums
        };
        let mut menu = vec![label(Command::Leave, title), label(Command::New, Msg::HistoryAlbumNew)];
        if active.is_some() {
            menu.push(label(Command::Edit, Msg::HistoryAlbumEdit));
            menu.push(label(Command::Delete, Msg::HistoryAlbumDelete));
        }
        menu.push(reload);
        for (i, (album, count)) in search.albums().entries().zip(search.album_counts()).enumerate() {
            // AppKit merges identical titles. Number even user-defined names.
            menu.push((Command::Open(i), trf(Msg::HistoryAlbumRow, &[&(i + 1), &album.name, count])));
        }
        menu
    }

    pub(super) fn configure_albums(&self, search: &HistorySearch) {
        let menu = &self.album_menu;
        menu.setEnabled(!self.loading.get() && self.album_path.borrow().is_some());
        menu.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistoryAlbums))));
        let help = if self.album_unavailable.get() {
            Msg::HistoryAlbumLoadFailed
        } else if search.album_counts().is_empty() {
            Msg::HistoryAlbumsEmptyHelp
        } else {
            Msg::HistoryAlbumsHelp
        };
        let mut help = tr(help).to_owned();
        if let Some(i) = search.active_album() {
            if let Some(album) = search.albums().entries().nth(i) {
                // Keep the full name and count available even on a narrow toolbar.
                let row = trf(Msg::HistoryAlbumRow, &[&(i + 1), &album.name, &search.album_counts()[i]]);
                help = format!("{row}\n{help}");
            }
        }
        let help = NSString::from_str(&help);
        menu.setToolTip(Some(&help));
        menu.setAccessibilityHelp(Some(&help));
        menu.removeAllItems();
        let mut selected = 0;
        for (i, (command, title)) in self.album_choices(search).into_iter().enumerate() {
            menu.addItemWithTitle(&NSString::from_str(&title));
            if Some(command) == search.active_album().map(Command::Open) {
                selected = i as isize;
            }
        }
        menu.selectItemAtIndex(selected);
    }

    pub(super) fn album_action(self: &Rc<Self>) {
        let Ok(index) = usize::try_from(self.album_menu.indexOfSelectedItem()) else { return };
        let Some(path) = self.album_path.borrow().clone() else { return };
        if self.loading.get() {
            return;
        }
        // Restore the menu before entering a modal loop. No UI or search
        // borrows may span a dialog, including one that receives an OCR update.
        let (command, active, previous) = {
            let search = self.search.borrow();
            let Some(&(command, _)) = self.album_choices(&search).get(index) else { return };
            self.configure_albums(&search);
            (command, search.active_album(), search.albums().clone())
        };
        let save = |book: SmartAlbums, next| {
            if self.search.borrow().albums() != &previous || self.album_path.borrow().as_ref() != Some(&path) {
                return Err(AlbumError::Conflict);
            }
            book.save(&path, &previous)?;
            self.search.borrow_mut().set_albums(book, next);
            Ok(())
        };
        match command {
            Command::Leave if active.is_none() => return,
            Command::Leave => self.search.borrow_mut().open_album(None),
            Command::Open(i) if Some(i) == active => return,
            Command::Open(i) => self.search.borrow_mut().open_album(Some(i)),
            Command::Reload => match SmartAlbums::load(&path) {
                Ok(book) => {
                    self.album_unavailable.set(false);
                    self.search.borrow_mut().set_albums(book, None);
                }
                Err(error) => return dialog::error(self.mtm, message(error)),
            },
            Command::New | Command::Edit => {
                let position = if command == Command::Edit { active } else { None };
                let initial = position.and_then(|i| previous.entries().nth(i)).cloned();
                let accepted = dialog::edit(self, initial, |draft| {
                    let mut updated = previous.clone();
                    let i = updated.put(position, draft)?;
                    save(updated, Some(i))
                });
                if !accepted {
                    return;
                }
            }
            Command::Delete => {
                let Some(i) = active else { return };
                let Some(entry) = previous.entries().nth(i) else { return };
                if !dialog::confirm_delete(self.mtm, &entry.name) {
                    return;
                }
                let mut updated = previous.clone();
                if let Err(error) = updated.remove(i).and_then(|()| save(updated, None)) {
                    return dialog::error(self.mtm, message(error));
                }
            }
        }
        let (now, local_day) = local_clock();
        self.sync_filters(now, local_day, None);
    }
}
