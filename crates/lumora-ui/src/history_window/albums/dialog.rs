use super::*;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn};

pub(super) fn error(mtm: MainThreadMarker, key: Msg) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryAlbums)));
    alert.setInformativeText(&NSString::from_str(tr(key)));
    alert.runModal();
}

pub(super) fn confirm_delete(mtm: MainThreadMarker, name: &str) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryAlbumDelete)));
    alert.setInformativeText(&NSString::from_str(&trf(Msg::HistoryAlbumConfirm, &[&name])));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    let delete = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::Delete)));
    delete.setHasDestructiveAction(true);
    delete.setKeyEquivalent(&NSString::new());
    alert.runModal() == NSAlertSecondButtonReturn
}

pub(super) fn edit(
    state: &Rc<State>,
    initial: Option<AlbumDraft>,
    mut save: impl FnMut(AlbumDraft) -> Result<(), AlbumError>,
) -> bool {
    let mtm = state.mtm;
    let alert = NSAlert::new(mtm);
    let title = if initial.is_some() { Msg::HistoryAlbumEdit } else { Msg::HistoryAlbumNew };
    alert.setMessageText(&NSString::from_str(tr(title)));
    alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryAlbumRuleHelp)));
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, 450.0, 218.0)));
    let initial = initial.unwrap_or_default();
    let label = |key, y| {
        let text = NSString::from_str(tr(key));
        let field = NSTextField::labelWithString(&text, mtm);
        field.setFrame(cg_rect(Rect::new(0.0, y + 5.0, 138.0, 20.0)));
        form.addSubview(&field);
        text
    };
    let name = NSTextField::textFieldWithString(&NSString::from_str(&initial.name), mtm);
    name.setFrame(cg_rect(Rect::new(140.0, 184.0, 310.0, 26.0)));
    name.setAccessibilityLabel(Some(&label(Msg::HistoryAlbumName, 184.0)));
    form.addSubview(&name);

    let input = |key, y, value: &str| {
        let field = NSSearchField::initWithFrame(NSSearchField::alloc(mtm), cg_rect(Rect::new(140.0, y, 310.0, 26.0)));
        field.setAccessibilityLabel(Some(&label(key, y)));
        field.setStringValue(&NSString::from_str(value));
        field.setSendsSearchStringImmediately(true);
        form.addSubview(&field);
        field
    };
    let fields = [
        input(Msg::HistoryAlbumKeywords, 148.0, &initial.keywords),
        input(Msg::HistoryAlbumTag, 112.0, &initial.tag),
        input(Msg::HistoryAlbumFrom, 76.0, &initial.from),
        input(Msg::HistoryAlbumThrough, 40.0, &initial.through),
    ];
    let preview = NSTextField::labelWithString(&NSString::new(), mtm);
    preview.setFrame(cg_rect(Rect::new(0.0, 4.0, 450.0, 24.0)));
    form.addSubview(&preview);
    let read = {
        let name = name.clone();
        let fields = fields.clone();
        Rc::new(move || AlbumDraft {
            name: name.stringValue().to_string(),
            keywords: fields[0].stringValue().to_string(),
            tag: fields[1].stringValue().to_string(),
            from: fields[2].stringValue().to_string(),
            through: fields[3].stringValue().to_string(),
        })
    };
    let refresh = {
        let weak = Rc::downgrade(state);
        let read = read.clone();
        Rc::new(move || {
            let Some(state) = weak.upgrade() else { return };
            let mut draft = read();
            // Preview conditions even before a name is chosen.
            draft.name = tr(Msg::HistoryAlbumName).to_owned();
            let text = match state.search.borrow().preview_album(draft) {
                Ok(count) => trf(Msg::HistoryAlbumPreview, &[&count]),
                Err(e) => tr(message(e)).to_owned(),
            };
            preview.setStringValue(&NSString::from_str(&text));
        })
    };
    refresh();
    state.album_preview.replace(Some(refresh.clone()));
    let target = ActionTarget::new(mtm, move |_| refresh());
    for field in &fields {
        // SAFETY: target is retained until the modal loop exits.
        unsafe {
            field.setTarget(Some(&target));
            field.setAction(Some(ActionTarget::action()));
        }
    }
    alert.setAccessoryView(Some(&form));
    alert.window().setInitialFirstResponder(Some(&name));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::Save)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    let mut accepted = false;
    while alert.runModal() == NSAlertFirstButtonReturn {
        match save(read()) {
            Ok(()) => {
                accepted = true;
                break;
            }
            Err(e @ (AlbumError::Conflict | AlbumError::Load | AlbumError::Full)) => {
                error(mtm, message(e));
                break;
            }
            Err(e) => alert.setInformativeText(&NSString::from_str(tr(message(e)))),
        }
    }
    state.album_preview.take();
    accepted
}
