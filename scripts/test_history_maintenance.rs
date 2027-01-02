// The history harness injects both production dialogs and the app methods.
#[derive(Default)]
struct TestGeneral {
    filename_template: String,
}

type MainThreadMarker = ();
#[allow(non_upper_case_globals)]
const NSAlertSecondButtonReturn: isize = 2;

thread_local! {
    static RENAME_TEMPLATE: RefCell<Option<String>> = RefCell::new(None);
    static BUTTONS: RefCell<std::collections::VecDeque<isize>> = RefCell::new(Default::default());
    static ALERTS: RefCell<Vec<Vec<String>>> = RefCell::new(Vec::new());
}

#[derive(Default)]
struct NSAlert(RefCell<Vec<String>>);
impl NSAlert {
    fn new(_: ()) -> Self {
        Self::default()
    }
    fn setMessageText(&self, value: &NSString) {
        self.0.borrow_mut().push(value.0.clone());
    }
    fn setInformativeText(&self, value: &NSString) {
        self.setMessageText(value);
    }
    fn addButtonWithTitle(&self, value: &NSString) {
        self.setMessageText(value);
    }
    fn runModal(&self) -> isize {
        ALERTS.with(|a| a.borrow_mut().push(self.0.take()));
        BUTTONS.with(|b| b.borrow_mut().pop_front().expect("unexpected confirmation"))
    }
}

mod duplicates {
    pub(super) fn list(_: (), alert: &super::NSAlert, lines: &[String]) {
        alert.0.borrow_mut().extend_from_slice(lines);
    }
}
pub mod rename {
    include!("rename_dialog.rs");
    fn edit(_: ()) -> Option<String> {
        RENAME_TEMPLATE.with(|t| t.take())
    }
}
pub mod integrity {
    include!("integrity_dialog.rs");
}

fn responses(answers: &[isize]) {
    BUTTONS.with(|b| {
        assert!(b.borrow().is_empty());
        b.borrow_mut().extend(answers);
    });
    ALERTS.with(|a| a.borrow_mut().clear());
}

fn click_maintenance(app: &Rc<App>, s: &Rc<State>, key: Msg) {
    choose_organize(s, key);
    app.dispatch_maintenance(s.list_export.take().expect("missing menu event"));
}

fn maintenance_rows(app: &Rc<App>, rows: Vec<HistoryItem>) {
    let revision = {
        let shared = app.history.borrow().index.clone();
        let mut state = shared.lock().unwrap();
        state.index.as_mut().unwrap().items = rows.clone();
        state.revision += 1;
        state.revision
    };
    app.history_loaded((rows, revision));
}

fn finish_maintenance(app: &Rc<App>) {
    finish_work();
    deliver(app, 0);
}

#[test]
fn history_rename_integrity_and_ocr_rule_actions_match_both_readmes() {
    for (language, path) in [(Language::En, "README.md"), (Language::ZhHans, "README.zh-CN.md")] {
        let doc = std::fs::read_to_string(path).unwrap();
        for key in [
            Msg::OcrRulesEdit,
            Msg::OcrRulesAdd,
            Msg::OcrRulesApply,
            Msg::OcrRulesOriginal,
            Msg::HistoryCopyVisibleText,
            Msg::HistoryRenameScreenshots,
            Msg::HistoryRenameReview,
            Msg::HistoryRenameUndo,
            Msg::HistoryIntegrity,
            Msg::HistoryIntegrityRepair,
        ] {
            assert!(doc.contains(key.text(language)), "{key:?} missing in {path}");
        }
        for literal in ["ocr-rules.json", "{date}", "{tag}", "{seq}", ".lumora"] {
            assert!(doc.contains(literal), "{literal} missing in {path}");
        }
    }
}

#[test]
fn history_rename_real_menu_preview_confirmation_undo_and_occupied_target() {
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(0, false);
        let dir = app.index_path.parent().unwrap();
        click_maintenance(&app, &s, Msg::HistoryRenameScreenshots);
        click_maintenance(&app, &s, Msg::HistoryRenameUndo);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryRenameNone), tr(Msg::HistoryRenameUndoNone)]);
        let movie = HistoryItem::new(dir.join("movie.mov"), ItemKind::Recording, FileMeta::default());
        maintenance_rows(&app, vec![movie]);
        s.select_all(true);
        click_maintenance(&app, &s, Msg::HistoryRenameScreenshots);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryRenameNoScreenshots)]);
        let path = dir.join("before.png");
        let doc = path.with_extension("lumora");
        let target = dir.join("new-1.png");
        std::fs::write(&path, b"image").unwrap();
        std::fs::write(&doc, b"edit").unwrap();
        let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
        row.document = Some(doc.clone());
        maintenance_rows(&app, vec![row]);
        s.select_all(true);
        let rename = |template: &str| {
            RENAME_TEMPLATE.with(|t| t.replace(Some(template.into())));
            choose_organize(&s, Msg::HistoryRenameScreenshots);
        };
        for (name, hint) in [("before", Msg::HistoryRenameNoChanges), ("{bad}", Msg::HistoryRenameInvalid)] {
            rename(name);
            app.dispatch_maintenance(s.list_export.take().unwrap());
            assert_eq!(app.warnings.take(), [tr(hint)]);
        }
        std::fs::write(&target, b"occupied").unwrap();
        responses(&[1]);
        rename("new-{seq}");
        assert!(s.list_export.take().is_none());
        let preview = ALERTS.with(|a| a.take().pop().unwrap());
        assert!(preview.iter().any(|line| line.contains(tr(Msg::HistoryRenameOccupied))));
        assert!(!preview.contains(&tr(Msg::HistoryRenameApply).to_owned()));
        assert_eq!(std::fs::read(&target).unwrap(), b"occupied");
        std::fs::remove_file(&target).unwrap();
        responses(&[1, 2]);
        rename("new-{seq}");
        assert!(s.list_export.take().is_none() && !app.index_path.exists());
        rename("new-{seq}");
        let preview = ALERTS.with(|a| a.take().pop().unwrap());
        assert!(preview.iter().any(|line| line.contains("new-1.lumora")));
        assert_eq!(preview.last().unwrap(), tr(Msg::HistoryRenameApply));
        app.dispatch_maintenance(s.list_export.take().unwrap());
        assert_eq!(app.history.borrow().pending_preferences, 1);
        finish_maintenance(&app);
        assert_eq!(app.history.borrow().snapshot[0].path, target);
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items[0].path, target);
        responses(&[1, 2]);
        click_maintenance(&app, &s, Msg::HistoryRenameUndo);
        assert!(target.exists() && app.history.borrow().last_rename.is_some());
        click_maintenance(&app, &s, Msg::HistoryRenameUndo);
        finish_maintenance(&app);
        assert!(app.history.borrow().last_rename.is_none() && path.exists() && doc.exists());
        assert_eq!(app.history.borrow().snapshot[0].path, path);
        assert_eq!(app.notices.take().last().unwrap().0, tr(Msg::HistoryRenameUndone));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(doc).unwrap();
        finish_tag_test(&app);
    }
}

#[test]
fn history_integrity_real_menu_empty_report_cancel_confirm_and_revision_conflict() {
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(0, false);
        let dir = app.index_path.parent().unwrap();
        MOCK_FOLDER.with(|p| p.replace(Some(dir.into())));
        let scan = |answers: &[isize]| {
            responses(answers);
            click_maintenance(&app, &s, Msg::HistoryIntegrity);
            finish_maintenance(&app);
            ALERTS.with(|a| a.take())
        };
        let empty = scan(&[1]);
        assert!(empty[0][1].contains(tr(Msg::HistoryIntegrityNoIssues)));
        let file = dir.join("Lumora 2024-04-01 at 13.00.00.png");
        std::fs::write(&file, b"unindexed").unwrap();
        let read_only = scan(&[1]);
        assert!(read_only[0].iter().any(|line| line.contains(tr(Msg::HistoryIntegrityReadOnly))));
        assert!(!read_only[0].contains(&tr(Msg::HistoryIntegrityRepair).into()));
        let gone = HistoryItem::new(dir.join("gone.png"), ItemKind::Screenshot, FileMeta::default());
        maintenance_rows(&app, vec![gone]);
        let cancelled = scan(&[2, 1]);
        assert_eq!(cancelled.len(), 2);
        assert_eq!(cancelled[1][1], trf(Msg::HistoryIntegrityConfirm, &[&1]));
        assert!(cancelled[1].iter().any(|line| line.contains(tr(Msg::HistoryIntegrityRemove))));
        assert!(!cancelled[1].iter().any(|line| line.contains("Lumora 2024")));
        assert!(!app.index_path.exists() && app.history.borrow().pending_preferences == 0);
        scan(&[2, 2]);
        let changed = app.history.borrow().snapshot.as_ref().clone();
        maintenance_rows(&app, changed);
        finish_maintenance(&app);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryIntegrityChanged)]);
        assert!(!app.index_path.exists());
        scan(&[2, 2]);
        finish_maintenance(&app);
        assert!(HistoryIndex::load(&app.index_path).unwrap().items.is_empty());
        assert!(app.history.borrow().snapshot.is_empty());
        assert_eq!(app.notices.take().last().unwrap().0, tr(Msg::HistoryIntegrityDone));
        assert_eq!(std::fs::read(&file).unwrap(), b"unindexed");
        std::fs::remove_file(file).unwrap();
        MOCK_FOLDER.with(|p| p.take());
        finish_tag_test(&app);
    }
}

#[test]
fn history_integrity_rejects_busy_and_closed_window_callbacks() {
    let (app, s) = tag_window(0, false);
    MOCK_FOLDER.with(|p| p.replace(Some(app.index_path.parent().unwrap().into())));
    responses(&[]);
    click_maintenance(&app, &s, Msg::HistoryIntegrity);
    click_maintenance(&app, &s, Msg::HistoryIntegrity);
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryIntegrityBusy)]);
    app.history.borrow_mut().close_window();
    finish_maintenance(&app);
    assert!(!app.history.borrow().integrity_running && !app.index_path.exists());
    MOCK_FOLDER.with(|p| p.take());
    finish_tag_test(&app);
}
