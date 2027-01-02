// Real history menu, preference queue, archive I/O and restore commit.
// Only the platform dialogs are simulated.
use history::backup::{Preview, Strategy};
thread_local! {
    static MOCK_FOLDER: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static RESTORE: Cell<Option<Strategy>> = const { Cell::new(None) };
    static PREVIEW: Cell<Option<Preview>> = const { Cell::new(None) };
}
pub mod mock_backup {
    use super::*;
    pub fn choose(_: (), info: Preview) -> Option<Strategy> {
        assert!(!preview_text(info).contains('{'));
        PREVIEW.set(Some(info));
        RESTORE.take()
    }
}

fn transfer_click(app: &Rc<App>, s: &Rc<State>, msg: Msg, file: &Path) {
    SAVE_TO.with(|p| p.replace(Some(file.to_owned())));
    choose_organize(s, msg);
    dispatch_export(app, s);
    finish_work();
    deliver(app, 0);
}

#[test]
fn history_backup_menu_round_trip_empty_restore_and_repeated_merge() {
    use lumora_core::annotate::Document;
    use lumora_core::lumora_doc::{self, ImageInfo, LumoraDoc};
    use std::fs;
    for lang in Language::ALL {
        set_language(lang);
        let (source, first) = tag_window(0, false);
        let (dest, second) = tag_window(0, false);
        let folder = dest.index_path.parent().unwrap().join("media");
        MOCK_FOLDER.with(|p| p.replace(Some(folder.clone())));
        let archive = dest.index_path.with_extension("lumorabackup");
        choose_organize(&first, Msg::HistoryBackup);
        dispatch_export(&source, &first);
        assert_eq!(source.warnings.take(), [tr(Msg::HistoryOverviewNoLibrary)]);
        let mut item = package_item(source.index_path.parent().unwrap(), "copy.png", 500);
        item.details.note = "comment".into();
        item.details.title = "合成".into();
        item.tags.insert("tag".into());
        item.ocr_text = Some("OCR".into());
        item.annotation_template = Some(AnnotationTemplate::blue_box());
        let image = ImageInfo { width_px: 1, height_px: 1, scale: 1.0 };
        let document =
            LumoraDoc::from_editor_state(&Document::new(image.size_points()), PACKAGE_PNG.to_vec(), image, None, 500);
        item.document = Some(lumora_doc::doc_path_for(&item.path));
        fs::write(item.editable_document().unwrap(), document.encode()).unwrap();
        let data = vec![item.clone()];
        source.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = data.clone();
        source.history_loaded((data, 1));
        first.update_query("no matches here");
        transfer_click(&source, &first, Msg::HistoryBackup, &archive);
        assert_eq!(source.notices.take()[0].0, tr(Msg::HistoryBackupSaved));
        assert_eq!(SAVE_PANELS.with(|p| p.take())[0].2, "lumorabackup");
        fs::remove_dir_all(source.index_path.parent().unwrap()).unwrap();

        transfer_click(&dest, &second, Msg::HistoryRestore, &archive);
        assert_eq!(PREVIEW.take(), Some(Preview { current: 0, incoming: 1, conflicts: 0 }));
        assert!(!folder.exists());
        assert_eq!(dest.history.borrow().pending_preferences, 0);
        RESTORE.set(Some(Strategy::Replace));
        transfer_click(&dest, &second, Msg::HistoryRestore, &archive);
        finish_work();
        deliver(&dest, 0);
        assert_eq!(dest.notices.take()[0].0, tr(Msg::HistoryRestored));
        assert_eq!(second.search.borrow().len(), 1);
        let loaded = HistoryIndex::load(&dest.index_path).unwrap();
        let row = &loaded.items[0];
        assert_eq!(row.details, item.details);
        assert_eq!(row.tags, item.tags);
        assert_eq!(row.annotation_template, item.annotation_template);
        assert_eq!(fs::read(&row.path).unwrap(), PACKAGE_PNG);
        assert_eq!(lumora_doc::read(row.editable_document().unwrap()).unwrap().png, PACKAGE_PNG);
        RESTORE.set(Some(Strategy::Merge));
        transfer_click(&dest, &second, Msg::HistoryRestore, &archive);
        assert_eq!(PREVIEW.take().unwrap().conflicts, 1);
        finish_work();
        deliver(&dest, 0);
        assert_eq!(dest.warnings.take(), [tr(Msg::HistoryMergeUnchanged)]);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
        fs::remove_file(archive).unwrap();
        MOCK_FOLDER.with(|p| p.take());
        finish_tag_test(&dest);
    }
}

#[test]
fn history_backup_busy_invalid_and_changed_preview_do_not_write() {
    use std::fs;
    let (app, s) = tag_window(0, false);
    let dir = app.index_path.parent().unwrap();
    let file = dir.join("test.lumorabackup");
    app.history.borrow_mut().cleanup_running = true;
    choose_organize(&s, Msg::HistoryRestore);
    dispatch_export(&app, &s);
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryBackupBusy)]);
    app.history.borrow_mut().cleanup_running = false;
    fs::write(&file, b"bad").unwrap();
    transfer_click(&app, &s, Msg::HistoryRestore, &file);
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryBackupCorrupt)]);
    let index = HistoryIndex { items: vec![package_item(dir, "row.png", 1)], ..Default::default() };
    index.save_backup(&file, &app.index_path).unwrap();
    RESTORE.set(Some(Strategy::Replace));
    transfer_click(&app, &s, Msg::HistoryRestore, &file);
    app.history.borrow().index.lock().unwrap().revision += 1;
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryBackupChanged)]);
    assert!(!app.index_path.exists());
    assert!(app.history.borrow().snapshot.is_empty());
    fs::remove_file(file).unwrap();
    fs::remove_file(dir.join("row.png")).unwrap();
    finish_tag_test(&app);
}
