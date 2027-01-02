// Real Organize command, alert content, PNG validation, both queues and disk
// publication. Only the native alert controls and save panel are simulated.
mod metadata_inspector {
    #[allow(non_upper_case_globals)]
    const NSAlertThirdButtonReturn: isize = 3;
    include!("metadata_inspector.rs");
}
mod metadata_png {
    include!("metadata_png.rs");
}
mod metadata_flow {
    include!("metadata_flow.rs");
}

mod history_metadata {
    use super::*;
    use history::CaptureSource;
    use std::fs;

    const PIXELS: [u8; 8] = [142, 37, 211, 0, 8, 9, 10, 127];

    fn png_bytes(embedded: bool, indexed: bool) -> Vec<u8> {
        let mut png = vec![];
        let mut encoder = png::Encoder::new(&mut png, 2, 1);
        encoder.set_depth(png::BitDepth::Eight);
        if indexed {
            encoder.set_color(png::ColorType::Indexed);
            encoder.set_palette(vec![142, 37, 211, 8, 9, 10]);
            encoder.set_trns(vec![0, 127]);
        } else {
            encoder.set_color(png::ColorType::Rgba);
        }
        let mut writer = encoder.write_header().unwrap();
        if embedded {
            let mut chunk = |name, payload: &[u8]| writer.write_chunk(png::chunk::ChunkType(name), payload).unwrap();
            chunk(*b"tEXt", b"Title\0Synthetic title");
            chunk(*b"eXIf", b"II*\0\x08\0\0\0\0\0\0\0\0\0");
            chunk(*b"pHYs", &[0, 0, 0x0e, 0xc4, 0, 0, 0x0e, 0xc4, 1]);
            chunk(*b"vpAg", b"synthetic private chunk");
        }
        writer.write_image_data(if indexed { &[0, 1] } else { &PIXELS }).unwrap();
        if embedded {
            writer.write_chunk(png::chunk::ChunkType(*b"iTXt"), b"note\0\0\0\0\0after pixels").unwrap();
        }
        writer.finish().unwrap();
        png
    }

    fn decoded(bytes: &[u8]) -> Vec<u8> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND);
        let mut reader = decoder.read_info().unwrap();
        let mut data = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut data).unwrap();
        assert_eq!((info.width, info.height, info.color_type), (2, 1, png::ColorType::Rgba));
        reader.finish().unwrap();
        data
    }

    struct Case {
        app: Rc<App>,
        state: Rc<State>,
        source: PathBuf,
        output: PathBuf,
        original: Vec<u8>,
        index: Vec<u8>,
        revision: u64,
    }

    impl Case {
        fn new(original: Vec<u8>, with_source: bool) -> Self {
            let (app, state) = tag_window(0, false);
            let dir = app.index_path.parent().unwrap();
            let source = dir.join("sample.png");
            let output = dir.join("result.png");
            fs::write(&source, &original).unwrap();
            let mut row = HistoryItem::new(source.clone(), ItemKind::Screenshot, FileMeta::of(&source).unwrap());
            row.created_at = 1_700_000_000;
            row.width_px = Some(900); // stale cache, not the PNG dimensions
            row.height_px = Some(600);
            if with_source {
                row.source =
                    CaptureSource::from_window("Sketch Lab".into(), "Mock\nCanvas".into()).unwrap().for_image(&source);
            }
            maintenance_rows(&app, vec![row]);
            app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().save(&app.index_path).unwrap();
            let index = fs::read(&app.index_path).unwrap();
            let revision = app.history.borrow().snapshot_revision;
            app.relabel_history();
            state.search.borrow_mut().set_selected(0, true);
            assert!(state.organize_menu.enabled.get());
            assert!(state.organize_menu.items.borrow().iter().any(|item| item == tr(Msg::MetadataMenu)));
            SAVE_PANELS.take();
            Self { app, state, source, output, original, index, revision }
        }

        fn review(&self, action: isize, dest: Option<&Path>) -> Vec<String> {
            responses(&[action]);
            SAVE_TO.set(dest.map(Path::to_owned));
            click_maintenance(&self.app, &self.state, Msg::MetadataMenu);
            finish_maintenance(&self.app);
            assert!(BUTTONS.take().is_empty());
            let mut alerts = ALERTS.take();
            assert_eq!(alerts.len(), 1);
            alerts.pop().unwrap()
        }

        fn finish(self) {
            assert!(!self.app.history.borrow().long_image_running);
            assert!(self.app.warnings.take().is_empty() && self.app.notices.take().is_empty());
            assert_eq!(self.app.history.borrow().snapshot_revision, self.revision);
            assert_eq!(fs::read(&self.app.index_path).unwrap(), self.index);
            assert_eq!(fs::read(&self.source).unwrap(), self.original);
            assert!(SAVE_TO.take().is_none() && WORK.take().is_empty() && MAIN.take().is_empty());
            fs::remove_file(self.source).unwrap();
            if self.output.exists() {
                fs::remove_file(self.output).unwrap();
            }
            finish_tag_test(&self.app);
        }
    }

    fn exercise_copies(indexed: bool) {
        let case = Case::new(png_bytes(true, indexed), true);
        let stripped = png_bytes(false, indexed);
        let alert = case.review(2, Some(&case.output));
        assert_eq!(alert[0], tr(Msg::MetadataTitle));
        assert!(alert.contains(&trf(Msg::MetadataApp, &[&"Sketch Lab"])));
        assert!(alert.contains(&trf(Msg::MetadataWindow, &[&"Mock Canvas"])));
        assert!(alert.contains(&trf(Msg::MetadataTime, &[&"2023-11-14 22:13:20Z"])));
        assert!(alert.contains(&trf(Msg::MetadataImage, &[&"sample.png", &2, &1])));
        assert!(alert.contains(&trf(Msg::MetadataCounts, &[&2, &1, &0, &1])));
        assert!(alert.contains(&trf(Msg::MetadataResolution, &[&3780, &3780])));
        assert!(alert[1].contains(&trf(Msg::MetadataStripPreview, &[&stripped.len()])));
        assert!(alert[1].contains(&trf(Msg::MetadataKeepPreview, &[&case.original.len()])));
        assert!(!alert.join("\n").contains("Synthetic title"));
        assert_eq!(
            &alert[alert.len() - 3..],
            [tr(Msg::HistoryStatsClose), tr(Msg::MetadataStrip), tr(Msg::MetadataKeep)]
        );
        assert_eq!(SAVE_PANELS.take()[0].1, tr(Msg::MetadataStripName));
        assert!(!case.output.exists());
        finish_maintenance(&case.app);
        assert_eq!(case.app.notices.take()[0].0, tr(Msg::MetadataSaved));
        let bytes = fs::read(&case.output).unwrap();
        assert_eq!(bytes, stripped);
        assert_eq!(decoded(&bytes), PIXELS);
        assert_eq!(decoded(&case.original), PIXELS);
        fs::remove_file(&case.output).unwrap();
        assert_eq!(case.review(3, Some(&case.output)), alert);
        assert_eq!(SAVE_PANELS.take()[0].1, tr(Msg::MetadataKeepName));
        finish_maintenance(&case.app);
        assert_eq!(case.app.notices.take()[0].0, tr(Msg::MetadataSaved));
        assert_eq!(fs::read(&case.output).unwrap(), case.original);
        case.finish();
    }

    #[test]
    #[ignore = "fresh process with default language"]
    fn default_english_entry() {
        assert_eq!(language(), Language::En);
        assert_eq!(tr(Msg::HistoryOrganize), "Organize…");
        assert_eq!(tr(Msg::MetadataMenu), "Screenshot Metadata Inspector…");
        exercise_copies(false);
    }

    #[test]
    fn localized_inspection_and_exports_preserve_indexed_transparency() {
        for lang in Language::ALL {
            set_language(lang);
            exercise_copies(true);
        }
    }

    #[test]
    fn missing_source_clean_png_and_both_cancellation_points() {
        let case = Case::new(png_bytes(false, false), false);
        let dialog = case.review(1, None);
        assert!(dialog.contains(&tr(Msg::MetadataNone).to_owned()));
        for key in [Msg::MetadataApp, Msg::MetadataWindow] {
            assert!(dialog.contains(&trf(key, &[&tr(Msg::MetadataUnknown)])));
        }
        assert!(SAVE_PANELS.take().is_empty());
        assert!(!case.app.history.borrow().long_image_running);
        case.review(2, None);
        assert_eq!(SAVE_PANELS.take().len(), 1);
        assert!(case.app.notices.take().is_empty() && !case.output.exists());
        case.finish();
    }

    #[test]
    fn source_and_existing_destinations_are_never_overwritten() {
        let case = Case::new(png_bytes(true, false), true);
        fs::hard_link(&case.source, &case.output).unwrap();
        for (button, path) in [(2, &case.source), (3, &case.output)] {
            case.review(button, Some(path));
            finish_maintenance(&case.app);
            assert_eq!(case.app.warnings.take(), [tr(Msg::HistoryLongDestination)]);
        }
        assert_eq!(fs::read(&case.output).unwrap(), case.original);
        fs::remove_file(&case.output).unwrap();
        case.review(2, Some(&case.output));
        fs::write(&case.output, b"existing").unwrap();
        finish_maintenance(&case.app);
        assert_eq!(case.app.warnings.take(), [tr(Msg::HistoryLongDestination)]);
        assert_eq!(fs::read(&case.output).unwrap(), b"existing");
        case.finish();
    }

    #[cfg(unix)]
    #[test]
    fn link_to_moved_original_before_read_or_after_preview_is_rejected() {
        use std::os::unix::fs::symlink;
        for before in [true, false] {
            let case = Case::new(png_bytes(true, false), true);
            if before {
                responses(&[]);
                click_maintenance(&case.app, &case.state, Msg::MetadataMenu);
            } else {
                case.review(2, Some(&case.output));
            }
            let moved = case.source.with_file_name("moved.png");
            fs::rename(&case.source, &moved).unwrap();
            symlink(&moved, &case.source).unwrap();
            finish_maintenance(&case.app);
            assert_eq!(case.app.warnings.take(), [tr(Msg::HistoryLongChanged)]);
            assert!(ALERTS.take().is_empty() && !case.output.exists());
            fs::rename(&moved, &case.source).unwrap();
            case.finish();
        }
    }

    #[test]
    fn unrelated_title_is_hidden_and_a_removed_index_row_stops_publication() {
        let mut case = Case::new(png_bytes(true, false), false);
        fs::write(&case.output, &case.original).unwrap();
        let mut row = case.app.history.borrow().snapshot[0].clone();
        row.source =
            CaptureSource::from_window("Unrelated".into(), "Unrelated".into()).unwrap().for_image(&case.output);
        fs::remove_file(&case.output).unwrap();
        maintenance_rows(&case.app, vec![row]);
        case.revision = case.app.history.borrow().snapshot_revision;
        case.state.search.borrow_mut().set_selected(0, true);
        let alert = case.review(3, Some(&case.output));
        assert!(!alert.join("\n").contains("Unrelated"));
        assert!(alert.contains(&trf(Msg::MetadataApp, &[&tr(Msg::MetadataUnknown)])));
        case.app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().remove(&case.source);
        finish_maintenance(&case.app);
        assert_eq!(case.app.warnings.take(), [tr(Msg::HistoryLongChanged)]);
        assert!(!case.output.exists());
        case.finish();
    }

    #[test]
    fn invalid_selection_and_corrupt_or_truncated_png_cannot_export() {
        let mut bad_idat = png_bytes(false, false);
        let data = bad_idat.windows(4).position(|w| w == b"IDAT").unwrap() + 4;
        bad_idat[data] ^= 1;
        for bytes in [bad_idat, png_bytes(true, false)[..39].to_vec()] {
            let case = Case::new(bytes, false);
            case.state.search.borrow_mut().set_selected(0, false);
            click_maintenance(&case.app, &case.state, Msg::MetadataMenu);
            assert_eq!(case.app.warnings.take(), [tr(Msg::MetadataSelect)]);
            assert!(WORK.take().is_empty());
            case.state.search.borrow_mut().set_selected(0, true);
            responses(&[]);
            click_maintenance(&case.app, &case.state, Msg::MetadataMenu);
            finish_maintenance(&case.app);
            assert_eq!(case.app.warnings.take(), [tr(Msg::MetadataDecode)]);
            assert!(ALERTS.take().is_empty() && SAVE_PANELS.take().is_empty());
            case.finish();
        }
    }
}
