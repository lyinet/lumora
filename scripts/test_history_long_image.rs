// The real menu, edit loops, app queues, sRGB stream encoder and index
// commit run on generated PNGs. Only AppKit and ImageIO are substituted.
mod long_pixels {
    include!("long_png.rs");

    pub fn decode_image(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().ok()?;
        let mut pixels = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut pixels).ok()?;
        assert_eq!(info.color_type, png::ColorType::Rgb);
        assert_eq!(info.bit_depth, png::BitDepth::Eight);
        Some((info.width as usize, info.height as usize, pixels))
    }

    pub fn bgra_pixels(source: &(usize, usize, Vec<u8>)) -> Option<(usize, usize, Vec<u8>)> {
        let bgra = source.2.chunks_exact(3).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
        Some((source.0, source.1, bgra))
    }
}

mod long_image {
    include!("long_dialog.rs");

    pub(super) mod dialog {
        use super::*;
        use std::collections::VecDeque;

        pub(crate) enum Input {
            Move(usize, usize),
            Layout(&'static str, &'static str),
            Trim(Vec<&'static str>),
            Cancel,
        }

        thread_local! {
            pub(crate) static INPUT: RefCell<VecDeque<Input>> = RefCell::new(VecDeque::new());
            pub(crate) static PROMPTS: RefCell<Vec<Vec<String>>> = RefCell::new(Vec::new());
        }

        fn answer() -> Input {
            INPUT.with(|q| q.borrow_mut().pop_front().expect("unexpected stitch panel"))
        }

        pub(super) fn arrange(_: (), names: &[String], setup: &mut Setup, help: &str) -> Option<Action> {
            let mut prompt = vec![help.to_owned()];
            prompt.extend_from_slice(names);
            PROMPTS.with(|p| p.borrow_mut().push(prompt));
            match answer() {
                Input::Move(from, to) => Some(Action::Move(from, to)),
                Input::Layout(gap, color) => {
                    setup.gap = gap.into();
                    setup.color = color.into();
                    Some(Action::Review)
                }
                Input::Cancel => None,
                _ => panic!("expected move or layout"),
            }
        }

        pub(super) fn crop(_: (), rows: &[Row], draft: &mut [String], help: &str) -> Option<()> {
            let mut prompt = vec![help.to_owned()];
            for (row, value) in rows.iter().zip(draft.iter()) {
                assert!(row.path.ends_with(".png"));
                prompt.extend([row.name.clone(), row.suggestion.clone(), value.clone()]);
            }
            PROMPTS.with(|p| p.borrow_mut().push(prompt));
            match answer() {
                Input::Trim(cuts) => {
                    assert_eq!(cuts.len(), rows.len() - 1);
                    for (entry, cut) in draft[1..].iter_mut().zip(cuts) {
                        *entry = cut.to_string();
                    }
                    Some(())
                }
                Input::Cancel => None,
                _ => panic!("expected crop"),
            }
        }
    }
}

mod history_long_image {
    use super::*;
    use long_image::dialog::{Input, Input::*, INPUT, PROMPTS};
    use std::fs;

    pub(super) fn png(path: &Path, width: u32, red: &[u8]) -> HistoryItem {
        let mut encoder = png::Encoder::new(fs::File::create(path).unwrap(), width, red.len() as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let bytes: Vec<_> = red.iter().flat_map(|&r| [r, 2, 1].repeat(width as usize)).collect();
        writer.write_image_data(&bytes).unwrap();
        writer.finish().unwrap();
        HistoryItem::new(path.to_path_buf(), ItemKind::Screenshot, FileMeta::of(path).unwrap())
    }

    pub(super) struct Case {
        pub(super) app: Rc<App>,
        pub(super) state: Rc<State>,
        pub(super) dir: PathBuf,
        pub(super) output: PathBuf,
    }

    impl Case {
        pub(super) fn new() -> Self {
            let (app, state) = tag_window(0, false);
            let dir = app.index_path.parent().unwrap().to_owned();
            MOCK_FOLDER.set(Some(dir.clone()));
            let times: Vec<_> = (0..=PAGE).map(|i| MIDNIGHT - i as u64).collect();
            let mut data = rows(&times);
            data[0] = png(&dir.join("lower.png"), 3, &[20, 30, 40]);
            data[1] = png(&dir.join("tail.png"), 1, &[50]);
            data[PAGE] = png(&dir.join("upper.png"), 3, &[10, 20, 30]);
            for (item, time) in data.iter_mut().zip(times) {
                item.created_at = time;
            }
            data[0].favorite = true;
            data[0].ocr_text = Some("synthetic".into());
            maintenance_rows(&app, data);
            app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().save(&app.index_path).unwrap();
            app.relabel_history();
            for i in [1, PAGE, 0] {
                state.search.borrow_mut().set_selected(i, true);
            }
            let output = dir.join("stitched.png");
            SAVE_PANELS.take();
            PROMPTS.take();
            Self { app, state, dir, output }
        }

        fn open(&self, inputs: Vec<Input>) {
            assert!(INPUT.replace(inputs.into()).is_empty());
            click_maintenance(&self.app, &self.state, Msg::HistoryLongImage);
        }

        fn reviewed(&self) {
            SAVE_TO.set(Some(self.output.clone()));
            self.open(vec![Layout("0", "#ffffff"), Trim(vec!["0", "0"])]);
            finish_maintenance(&self.app);
            assert!(self.app.history.borrow().long_image_running);
        }

        pub(super) fn finish(self) {
            assert!(!self.app.history.borrow().long_image_running);
            assert!(INPUT.take().is_empty() && WORK.take().is_empty() && MAIN.take().is_empty());
            assert!(SAVE_TO.take().is_none());
            MOCK_FOLDER.take();
            for name in ["upper.png", "lower.png", "tail.png"] {
                fs::remove_file(self.dir.join(name)).unwrap();
            }
            if self.output.exists() {
                fs::remove_file(self.output).unwrap();
            }
            finish_tag_test(&self.app);
        }
    }

    #[test]
    fn localized_menu_reorders_across_pages_and_round_trips_png_and_index() {
        for lang in Language::ALL {
            set_language(lang);
            let case = Case::new();
            let app = &case.app;
            let before = HistoryIndex::load(&app.index_path).unwrap();
            let rev = app.history.borrow().snapshot_revision;
            assert!(case.state.organize_menu.items.borrow().contains(&tr(Msg::HistoryLongImage).to_owned()));
            SAVE_TO.set(Some(case.output.clone()));
            case.open(vec![
                Move(2, 0),
                Layout("-1", "#ffffff"),
                Layout("1", "#0a141e"),
                Trim(vec!["3", "0"]),
                Trim(vec!["2", "0"]),
            ]);
            finish_maintenance(app);
            let prompts = PROMPTS.take();
            assert_eq!(prompts[0][1..], ["1. lower.png", "2. tail.png", "3. upper.png"]);
            assert_eq!(prompts[1][1..], ["1. upper.png", "2. lower.png", "3. tail.png"]);
            assert_eq!(prompts[2][0], trf(Msg::HistoryLongInvalid, &[&4096]));
            assert_eq!(prompts[3][0], tr(Msg::HistoryLongTrimHelp));
            assert_eq!(prompts[3][5], trf(Msg::HistoryLongSuggestion, &[&2]));
            assert_eq!(prompts[3][6], "0");
            assert_eq!(prompts[4][0], tr(Msg::HistoryLongCrop));
            assert_eq!(prompts[4][6], "3");
            assert_eq!(SAVE_PANELS.take(), [(case.dir.clone(), tr(Msg::HistoryLongName).into(), "png".into())]);
            assert!(!case.output.exists());
            finish_maintenance(app);
            let decoded = long_pixels::decode_image(&fs::read(&case.output).unwrap()).unwrap();
            let blank = [10, 20, 30].repeat(3);
            let expected = [
                [10, 2, 1].repeat(3),
                [20, 2, 1].repeat(3),
                [30, 2, 1].repeat(3),
                blank.clone(),
                [40, 2, 1].repeat(3),
                blank,
                vec![10, 20, 30, 50, 2, 1, 10, 20, 30],
            ]
            .concat();
            assert_eq!(decoded, (3, 7, expected));
            let saved = HistoryIndex::load(&app.index_path).unwrap();
            let new = saved.get(&case.output).unwrap();
            assert_eq!(new.dimensions(), Some((3, 7)));
            assert_eq!(new.kind, ItemKind::Screenshot);
            assert!(new.ocr_text.is_none() && !new.favorite && new.document.is_none());
            assert_eq!(saved.items.len(), before.items.len() + 1);
            for item in &before.items {
                assert_eq!(saved.get(&item.path), Some(item));
                if item.file_identity.is_some() {
                    assert_eq!(history::SourceFile::of(&item.path), item.file_identity);
                }
            }
            assert_eq!(*app.history.borrow().snapshot, saved.items);
            assert_eq!(app.history.borrow().snapshot_revision, rev + 1);
            assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryLongSaved));
            assert!(app.warnings.take().is_empty());
            case.finish();
        }
    }

    #[test]
    fn empty_single_and_mixed_selections_do_not_open_panels() {
        let case = Case::new();
        case.state.select_all(false);
        case.open(vec![]);
        case.state.search.borrow_mut().set_selected(0, true);
        case.open(vec![]);
        let mut items = (*case.app.history.borrow().snapshot).clone();
        items[1].kind = ItemKind::Recording;
        maintenance_rows(&case.app, items);
        case.state.search.borrow_mut().set_selected(1, true);
        case.open(vec![]);
        assert_eq!(case.app.warnings.take().len(), 3);
        assert!(PROMPTS.take().is_empty());
        case.finish();
    }

    #[test]
    fn cancellation_at_every_panel_and_expired_window_leave_no_files() {
        let case = Case::new();
        let original = fs::read(&case.app.index_path).unwrap();
        case.open(vec![Cancel]);
        case.open(vec![Layout("1", "#000000"), Cancel]);
        finish_maintenance(&case.app);
        case.open(vec![Layout("1", "#000000"), Trim(vec!["0", "0"])]);
        finish_maintenance(&case.app);
        assert_eq!(SAVE_PANELS.take().len(), 1);
        case.open(vec![Layout("1", "#000000")]);
        click_maintenance(&case.app, &case.state, Msg::HistoryLongImage);
        assert_eq!(case.app.warnings.take(), [tr(Msg::ToastBusy)]);
        case.app.history.borrow_mut().close_window();
        finish_maintenance(&case.app);
        assert!(!case.output.exists());
        assert_eq!(fs::read(&case.app.index_path).unwrap(), original);
        case.finish();
    }

    #[test]
    fn changed_sources_existing_destinations_and_index_conflicts_are_safe() {
        for failure in ["replace", "occupied", "document", "disk", "removed"] {
            let case = Case::new();
            case.reviewed();
            let doc = case.output.with_extension("lumora");
            let expected = match failure {
                "replace" => {
                    let temp = case.dir.join("replacement.png");
                    png(&temp, 3, &[11, 20, 30]);
                    fs::rename(temp, case.dir.join("upper.png")).unwrap();
                    Msg::HistoryLongChanged
                }
                "occupied" => {
                    fs::write(&case.output, b"keep existing file").unwrap();
                    Msg::HistoryLongDestination
                }
                "document" => {
                    fs::write(&doc, b"orphan").unwrap();
                    Msg::HistoryLongDestination
                }
                "disk" => {
                    let json = fs::read_to_string(&case.app.index_path).unwrap();
                    fs::write(&case.app.index_path, json.replacen('{', "{\"future\":true,", 1)).unwrap();
                    Msg::HistoryLongChanged
                }
                _ => {
                    case.app
                        .history
                        .borrow()
                        .index
                        .lock()
                        .unwrap()
                        .index
                        .as_mut()
                        .unwrap()
                        .remove(&case.dir.join("upper.png"));
                    Msg::HistoryLongChanged
                }
            };
            let before = fs::read(&case.app.index_path).unwrap();
            let rev = case.app.history.borrow().snapshot_revision;
            finish_maintenance(&case.app);
            assert_eq!(case.app.warnings.take(), [tr(expected)], "{failure}");
            assert!(case.app.notices.take().is_empty());
            assert_eq!(fs::read(&case.app.index_path).unwrap(), before);
            assert_eq!(case.app.history.borrow().snapshot_revision, rev);
            assert!(case
                .app
                .history
                .borrow()
                .index
                .lock()
                .unwrap()
                .index
                .as_ref()
                .unwrap()
                .get(&case.output)
                .is_none());
            if failure == "occupied" {
                assert_eq!(fs::read(&case.output).unwrap(), b"keep existing file");
            } else {
                assert!(!case.output.exists());
            }
            if failure == "document" {
                assert_eq!(fs::read(&doc).unwrap(), b"orphan");
                fs::remove_file(doc).unwrap();
            }
            case.finish();
        }
    }
}
