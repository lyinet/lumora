// The panel runs the production draft/preview logic. Only AppKit's inputs
// and text rasterizer are simulated with deterministic synthetic glyphs.
mod comparison {
    include!("collage_dialog.rs");

    pub(super) mod dialog {
        use super::*;

        thread_local! {
            pub(crate) static PROBLEMS: RefCell<Vec<String>> = RefCell::new(Vec::new());
            pub(crate) static PREVIEW: RefCell<Vec<u8>> = RefCell::new(Vec::new());
            pub(crate) static CANCEL: Cell<bool> = const { Cell::new(false) };
        }

        pub(super) fn problems(_: (), issues: &[String]) {
            PROBLEMS.set(issues.to_owned());
        }

        pub(super) fn run(_: (), preview: Preview) -> Option<Composition> {
            assert_eq!(preview.names().collect::<Vec<_>>(), ["lower.png", "tail.png", "upper.png"]);
            if CANCEL.replace(false) {
                return None;
            }
            let mut draft = Draft {
                mode: Mode::Horizontal,
                gap: "4097".into(),
                color: "#0A141E".into(),
                titles: vec![Title::Hidden; 3],
            };
            let no_text = |_: &str, _: usize, _: usize, _: bool| -> Option<Vec<u8>> { panic!("unexpected title") };
            assert_eq!(draft.render(&preview, no_text).err().unwrap(), trf(Msg::HistoryLongInvalid, &[&4096]));
            draft.gap = "2".into();
            assert_eq!(draft.render(&preview, no_text).unwrap().0.dimensions(), (13, 3));
            draft.mode = Mode::Vertical;
            assert_eq!(draft.render(&preview, no_text).unwrap().0.dimensions(), (3, 13));
            draft.mode = Mode::Grid;
            draft.titles[0] = Title::FileName;
            draft.titles[2] = Title::Custom(" ".into());
            assert_eq!(
                draft.render(&preview, no_text).err().unwrap(),
                trf(Msg::HistoryCollageInvalidTitle, &[&3, &120])
            );
            draft.titles[2] = Title::Custom("新版 B".into());
            let mut seen = Vec::new();
            let (sheet, status) = draft
                .render(&preview, |s, w, h, dark| {
                    assert_eq!((w, h, dark), (192, 36, false));
                    seen.push(s.to_owned());
                    let mut pixels = vec![0; w * h * 4];
                    let i = 4 * (18 * w + 96);
                    pixels[i..i + 4].copy_from_slice(&[3, 4, seen.len() as u8, 255]);
                    Some(pixels)
                })
                .unwrap();
            assert_eq!(seen, ["lower.png", "新版 B"]);
            assert_eq!(status, trf(Msg::HistoryCollagePreview, &[&386, &80]));
            let (w, h, pixels) = sheet.thumbnail();
            assert_eq!((w, h), (386, 80));
            PREVIEW.set(pixels);
            Some(sheet)
        }
    }
}

mod history_collage {
    use super::*;
    use comparison::dialog::{CANCEL, PREVIEW, PROBLEMS};
    use history_long_image::{png, Case};
    use std::fs;

    fn open(case: &Case) {
        assert!(case.state.organize_menu.items.borrow().contains(&tr(Msg::HistoryCollage).into()));
        click_maintenance(&case.app, &case.state, Msg::HistoryCollage);
    }

    #[test]
    fn localized_live_preview_matches_exported_png_and_reloaded_history() {
        for lang in Language::ALL {
            set_language(lang);
            let case = Case::new();
            let app = &case.app;
            let before = HistoryIndex::load(&app.index_path).unwrap();
            let revision = app.history.borrow().snapshot_revision;
            SAVE_TO.set(Some(case.output.clone()));
            open(&case);
            finish_maintenance(app);
            assert_eq!(SAVE_PANELS.take(), [(case.dir.clone(), tr(Msg::HistoryCollageName).into(), "png".into())]);
            assert!(!case.output.exists());
            finish_maintenance(app);
            let (w, h, bytes) = long_pixels::decode_image(&fs::read(&case.output).unwrap()).unwrap();
            assert_eq!((w, h), (386, 80));
            let preview = PREVIEW.take();
            assert_eq!(preview.len(), w * h * 4);
            assert_eq!(bytes.len(), w * h * 3);
            for (rgb, bgra) in bytes.chunks_exact(3).zip(preview.chunks_exact(4)) {
                assert_eq!(rgb, [bgra[2], bgra[1], bgra[0]]);
            }
            let pixel = |x: usize, y: usize| &bytes[(y * w + x) * 3..][..3];
            assert_eq!(pixel(96, 18), [1, 4, 3]);
            assert_eq!(pixel(290, 18), [10, 20, 30]);
            assert_eq!(pixel(96, 59), [2, 4, 3]);
            assert_eq!(pixel(95, 36), [20, 2, 1]);
            assert_eq!(pixel(289, 37), [50, 2, 1]);
            assert_eq!(pixel(95, 79), [30, 2, 1]);
            assert_eq!(pixel(193, 37), [10, 20, 30]);
            assert_eq!(pixel(200, 79), [10, 20, 30]);
            let saved = HistoryIndex::load(&app.index_path).unwrap();
            assert_eq!(saved.get(&case.output).unwrap().dimensions(), Some((386, 80)));
            assert_eq!(saved.items.len(), before.items.len() + 1);
            for item in &before.items {
                assert_eq!(saved.get(&item.path), Some(item));
                if item.file_identity.is_some() {
                    assert_eq!(history::SourceFile::of(&item.path), item.file_identity);
                }
            }
            assert_eq!(app.history.borrow().snapshot_revision, revision + 1);
            assert_eq!(*app.history.borrow().snapshot, saved.items);
            assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryCollageSaved));
            assert!(PROBLEMS.take().is_empty());
            case.finish();
        }
    }

    #[test]
    fn missing_and_replaced_slots_before_review_and_after_save_are_marked() {
        for lang in Language::ALL {
            set_language(lang);
            for after_review in [false, true] {
                let case = Case::new();
                let before = fs::read(&case.app.index_path).unwrap();
                if after_review {
                    SAVE_TO.set(Some(case.output.clone()));
                }
                open(&case);
                if after_review {
                    finish_maintenance(&case.app);
                    assert!(!PREVIEW.take().is_empty());
                }
                let missing = case.dir.join("tail.png");
                let moved = case.dir.join("hidden.png");
                let temp = case.dir.join("replacement.png");
                png(&temp, 3, &[11, 20, 30]);
                fs::rename(temp, case.dir.join("upper.png")).unwrap();
                fs::rename(&missing, &moved).unwrap();
                finish_maintenance(&case.app);
                assert_eq!(
                    PROBLEMS.take(),
                    [
                        format!("2. {} · tail.png", tr(Msg::HistoryCollageMissing)),
                        format!("3. {} · upper.png", tr(Msg::HistoryCollageReplaced))
                    ]
                );
                assert_eq!(SAVE_PANELS.take().len(), usize::from(after_review));
                assert!(case.app.notices.take().is_empty());
                assert!(!case.output.exists());
                assert_eq!(fs::read(&case.app.index_path).unwrap(), before);
                fs::rename(moved, missing).unwrap();
                case.finish();
            }
        }
    }

    #[test]
    fn cancel_busy_and_invalid_selections_never_write() {
        let case = Case::new();
        CANCEL.set(true);
        open(&case);
        open(&case);
        assert_eq!(case.app.warnings.take(), [tr(Msg::ToastBusy)]);
        finish_maintenance(&case.app);
        assert!(SAVE_PANELS.take().is_empty());
        case.state.select_all(false);
        open(&case);
        case.state.select_all(true);
        open(&case);
        assert_eq!(case.app.warnings.take(), [tr(Msg::HistoryCollage); 2]);
        assert!(!case.output.exists());
        case.finish();
    }
}
