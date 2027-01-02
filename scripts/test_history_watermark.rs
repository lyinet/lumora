// Exercise the actual history actions, settings validation, compositor, PNG
// stream and index publication. Replace only AppKit, fonts and source ImageIO.
mod watermark {
    include!("watermark_dialog.rs");

    pub(super) mod dialog {
        use super::*;
        use std::collections::VecDeque;

        thread_local! {
            pub(crate) static EDITS: RefCell<VecDeque<Draft>> = RefCell::new(VecDeque::new());
            pub(crate) static CHOICES: RefCell<VecDeque<Choice>> = RefCell::new(VecDeque::new());
            pub(crate) static HELP: RefCell<Vec<String>> = RefCell::new(Vec::new());
            pub(crate) static PANELS: RefCell<Vec<(String,Vec<String>)>> = RefCell::new(Vec::new());
            pub(crate) static SAMPLE: RefCell<Vec<u8>> = RefCell::new(Vec::new());
        }

        pub(super) fn edit(_: (), draft: &mut Draft, help: &str) -> Option<()> {
            HELP.with_borrow_mut(|v| v.push(help.into()));
            *draft = EDITS.with_borrow_mut(|v| v.pop_front())?;
            Some(())
        }

        pub(super) fn draw(text: &str, size: usize) -> Option<(usize, usize, Vec<u8>)> {
            assert_eq!((text, size), ("Demo 字", 16));
            Some((2, 1, vec![90, 60, 30, 255, 0, 20, 80, 128]))
        }

        pub(super) fn show(_: (), title: &str, lines: &[String], preview: Option<&Preview>) -> Choice {
            PANELS.with_borrow_mut(|v| v.push((title.into(), lines.to_vec())));
            if let Some(p) = preview {
                SAMPLE.set(p.sample().map_or_else(Vec::new, |(_, _, bytes)| bytes.to_vec()));
                CHOICES.with_borrow_mut(|v| v.pop_front().expect("unexpected review"))
            } else {
                Choice::Cancel
            }
        }
    }
}

mod history_watermark {
    use super::*;
    use history_long_image::{png, Case};
    use lumora_core::history::watermark::Draft;
    use std::fs;
    use watermark::{
        dialog::{CHOICES, EDITS, HELP, PANELS, SAMPLE},
        Choice,
    };

    fn draft(position: usize) -> Draft {
        Draft { text: "Demo 字".into(), position, font: "16".into(), margin: "0".into(), opacity: "50".into() }
    }

    fn open(case: &Case, edits: Vec<Draft>, choices: Vec<Choice>) {
        assert!(case.state.organize_menu.items.borrow().contains(&tr(Msg::HistoryWatermark).to_owned()));
        assert!(CHOICES.replace(choices.into()).is_empty());
        assert!(EDITS.replace(edits.into()).is_empty());
        PANELS.take();
        HELP.take();
        SAMPLE.take();
        click_maintenance(&case.app, &case.state, Msg::HistoryWatermark);
    }

    fn rgba(path: &Path) -> Vec<u8> {
        let mut reader = png::Decoder::new(std::io::BufReader::new(fs::File::open(path).unwrap())).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height, info.color_type), (3, 3, png::ColorType::Rgba));
        pixels
    }

    #[test]
    fn localized_review_and_png_match_pixel_for_pixel_originals_and_failed_rows_survive() {
        for lang in Language::ALL {
            set_language(lang);
            let case = Case::new();
            let app = &case.app;
            let before = HistoryIndex::load(&app.index_path).unwrap();
            let bytes = fs::read(&app.index_path).unwrap();
            let names = ["lower.png", "tail.png", "upper.png"];
            let originals = names.map(|name| fs::read(case.dir.join(name)).unwrap());
            let revision = app.history.borrow().snapshot_revision;
            let existing = case.dir.join("lower-wm-1.png");
            fs::write(&existing, b"keep").unwrap();
            let lower = case.dir.join("lower-wm-2.png");
            let upper = case.dir.join("upper-wm-1.png");
            let invalid = Draft { opacity: "101".into(), ..draft(0) };
            open(&case, vec![invalid, draft(0), draft(8)], vec![Choice::Back, Choice::Create]);
            finish_maintenance(app);
            assert_eq!(HELP.take()[1], trf(Msg::WatermarkInvalid, &[&tr(Msg::WatermarkOpacity)]));
            assert!(SAVE_PANELS.take().is_empty());
            let first = SAMPLE.take();
            assert_eq!(&first[..4], &[45, 31, 25, 255]);
            SAVE_TO.set(Some(case.dir.clone()));
            finish_maintenance(app);
            let panels = PANELS.take();
            assert_eq!(panels.len(), 2);
            let (title, lines) = &panels[1];
            assert_eq!(title, &trf(Msg::WatermarkReview, &[&2, &3]));
            assert_eq!(lines.len(), 3);
            assert!(lines[0].contains(&trf(Msg::WatermarkReady, &[&1, &2])));
            assert!(lines[1].contains(tr(Msg::WatermarkFit)));
            for (i, line) in lines.iter().enumerate() {
                assert!(line.starts_with(&format!("{}. ", i + 1)) && line.ends_with(names[i]));
            }
            assert_eq!(
                SAVE_PANELS.take(),
                [(PathBuf::new(), tr(Msg::WatermarkChoose).into(), tr(Msg::WatermarkCreate).into())]
            );
            assert!(!lower.exists() && !upper.exists());
            assert_eq!(fs::read(&app.index_path).unwrap(), bytes);
            let preview = SAMPLE.take();
            assert_eq!(preview.len(), 36);
            assert_eq!(&preview[28..], &[45, 31, 35, 255, 1, 11, 70, 255]);
            finish_maintenance(app);
            let pixels = rgba(&lower);
            assert_eq!(pixels.len(), preview.len());
            for (a, b) in pixels.chunks_exact(4).zip(preview.chunks_exact(4)) {
                assert_eq!(a, [b[2], b[1], b[0], b[3]]);
            }
            assert_eq!(&rgba(&upper)[28..], &[30, 31, 45, 255, 62, 11, 1, 255]);
            assert_eq!(fs::read(&existing).unwrap(), b"keep");
            assert!(!case.dir.join("tail-wm-1.png").exists());
            let saved = HistoryIndex::load(&app.index_path).unwrap();
            assert_eq!(saved.items.len(), before.items.len() + 2);
            assert_eq!(app.history.borrow().snapshot_revision, revision + 2);
            assert_eq!(*app.history.borrow().snapshot, saved.items);
            for old in &before.items {
                assert_eq!(saved.get(&old.path), Some(old));
            }
            for (i, name) in names.iter().enumerate() {
                assert_eq!(fs::read(case.dir.join(name)).unwrap(), originals[i]);
            }
            let report = PANELS.take();
            assert_eq!(report[0].0, trf(Msg::WatermarkReport, &[&2, &3]));
            assert!(report[0].1[1].contains(tr(Msg::WatermarkFit)));
            for (i, path) in [(0, lower), (2, upper)] {
                assert!(report[0].1[i].contains(path.file_name().unwrap().to_str().unwrap()));
                assert_eq!(saved.get(&path).unwrap().dimensions(), Some((3, 3)));
                fs::remove_file(path).unwrap();
            }
            fs::remove_file(existing).unwrap();
            case.finish();
        }
    }

    #[test]
    fn changed_after_confirmation_is_localized_and_does_not_block_later_items() {
        let case = Case::new();
        let app = &case.app;
        let before = HistoryIndex::load(&app.index_path).unwrap();
        SAVE_TO.set(Some(case.dir.clone()));
        open(&case, vec![draft(4)], vec![Choice::Create]);
        finish_maintenance(app);
        let replacement = case.dir.join("swap.png");
        png(&replacement, 3, &[4, 5, 6]);
        let lower = case.dir.join("lower.png");
        fs::rename(replacement, &lower).unwrap();
        let bytes = fs::read(&lower).unwrap();
        finish_maintenance(app);
        let panels = PANELS.take();
        let (title, lines) = &panels[1];
        assert_eq!(title, &trf(Msg::WatermarkReport, &[&1, &3]));
        assert!(lines[0].ends_with("lower.png") && lines[0].contains(tr(Msg::WatermarkChanged)));
        assert!(lines[1].ends_with("tail.png") && lines[1].contains(tr(Msg::WatermarkFit)));
        assert!(lines[2].contains("upper-wm-1.png"));
        assert_eq!(fs::read(lower).unwrap(), bytes);
        assert!(!case.dir.join("lower-wm-1.png").exists());
        let saved = HistoryIndex::load(&app.index_path).unwrap();
        assert_eq!(saved.items.len(), before.items.len() + 1);
        fs::remove_file(case.dir.join("upper-wm-1.png")).unwrap();
        case.finish();
    }

    #[test]
    fn cancel_stale_no_hits_and_busy_never_publish() {
        for mode in 0..5 {
            let case = Case::new();
            let app = &case.app;
            let bytes = fs::read(&app.index_path).unwrap();
            let choices = match mode {
                0 => vec![Choice::Cancel],
                1 => vec![],
                2 | 3 => vec![Choice::Create],
                _ => vec![Choice::Back],
            };
            let mut edit = draft(8);
            if mode == 2 {
                edit.margin = "50".into();
            }
            open(&case, vec![edit], choices);
            click_maintenance(app, &case.state, Msg::HistoryWatermark);
            assert_eq!(app.warnings.take(), [tr(Msg::ToastBusy)]);
            if mode == 1 {
                app.history.borrow().generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            finish_maintenance(app);
            assert_eq!(SAVE_PANELS.take().len(), usize::from(mode == 3));
            if mode == 2 {
                assert!(SAMPLE.take().is_empty());
                assert_eq!(PANELS.take()[0].0, tr(Msg::WatermarkNoMatches));
            }
            assert_eq!(fs::read(&app.index_path).unwrap(), bytes);
            assert!(CHOICES.take().is_empty());
            case.state.select_all(false);
            click_maintenance(app, &case.state, Msg::HistoryWatermark);
            assert_eq!(app.warnings.take(), [tr(Msg::HistoryWatermark)]);
            case.finish();
        }
    }

    #[test]
    fn failed_encode_leaves_no_file_and_the_next_row_can_commit() {
        use lumora_core::history::{
            long_image::Error,
            watermark::{Failure, Status},
        };
        let case = Case::new();
        let mut index = HistoryIndex::load(&case.app.index_path).unwrap();
        let count = index.items.len();
        let selection = case.state.search.borrow().checked_watermark().unwrap();
        let stamp = draft(0).rasterize(|_, _| Some((2, 1, vec![255; 8]))).unwrap();
        let preview = selection.prepare(stamp, long_flow::decode);
        let mut calls = 0;
        let results = preview.publish(
            &case.dir,
            long_flow::decode,
            |image, file| {
                calls += 1;
                if calls == 1 {
                    use std::io::Write;
                    file.write_all(b"incomplete synthetic PNG")?;
                    return Err(std::io::ErrorKind::WriteZero.into());
                }
                long_pixels::write_watermark_png(image, file)
            },
            |staged| staged.commit(&mut index, &case.app.index_path),
        );
        assert_eq!(calls, 2);
        assert_eq!(results[0].status, Status::Failed(Failure::File(Error::Write)));
        assert_eq!(results[1].status, Status::Failed(Failure::DoesNotFit));
        let upper = case.dir.join("upper-wm-1.png");
        assert_eq!(results[2].status, Status::Saved(upper.clone()));
        assert!(!case.dir.join("lower-wm-1.png").exists());
        assert_eq!(index.items.len(), count + 1);
        assert_eq!(HistoryIndex::load(&case.app.index_path).unwrap().items, index.items);
        fs::remove_file(upper).unwrap();
        case.finish();
    }

    #[test]
    fn index_conflict_and_invalid_folder_mark_each_row_without_stray_copies() {
        for conflict in [false, true] {
            let case = Case::new();
            let app = &case.app;
            let folder = if conflict { case.dir.clone() } else { case.dir.join("lower.png") };
            SAVE_TO.set(Some(folder));
            let before = fs::read(case.dir.join("lower.png")).unwrap();
            let revision = app.history.borrow().snapshot_revision;
            open(&case, vec![draft(0)], vec![Choice::Create]);
            finish_maintenance(app);
            if conflict {
                let json = fs::read_to_string(&app.index_path).unwrap();
                fs::write(&app.index_path, json.replacen('{', "{\"future\":true,", 1)).unwrap();
            }
            let bytes = fs::read(&app.index_path).unwrap();
            finish_maintenance(app);
            let panels = PANELS.take();
            assert_eq!(panels[1].0, trf(Msg::WatermarkReport, &[&0, &3]));
            let reason = if conflict { Msg::WatermarkChanged } else { Msg::WatermarkWrite };
            for (i, source) in [(0, "lower.png"), (2, "upper.png")] {
                let line = &panels[1].1[i];
                assert!(line.contains(&trf(Msg::WatermarkFailed, &[&tr(reason)])) && line.ends_with(source));
            }
            assert_eq!(fs::read(&app.index_path).unwrap(), bytes);
            assert_eq!(fs::read(case.dir.join("lower.png")).unwrap(), before);
            assert_eq!(app.history.borrow().snapshot_revision, revision);
            case.finish();
        }
    }

    #[test]
    fn missing_first_item_uses_first_valid_sample_and_keeps_original_row_numbers() {
        let case = Case::new();
        let lower = case.dir.join("lower.png");
        let moved = case.dir.join("hidden.png");
        fs::rename(&lower, &moved).unwrap();
        open(&case, vec![draft(0)], vec![Choice::Cancel]);
        finish_maintenance(&case.app);
        let panels = PANELS.take();
        assert_eq!(panels[0].0, trf(Msg::WatermarkReview, &[&1, &3]));
        assert!(panels[0].1[0].contains(tr(Msg::WatermarkChanged)));
        assert!(panels[0].1[2].starts_with("3. ") && panels[0].1[2].ends_with("upper.png"));
        assert_eq!(&SAMPLE.take()[..4], &[45, 31, 20, 255]);
        assert!(SAVE_PANELS.take().is_empty());
        fs::rename(moved, lower).unwrap();
        case.finish();
    }

    #[test]
    fn pasted_unicode_breaks_reprompt_in_each_language_before_preview() {
        use lumora_core::history::watermark::MAX_TEXT;
        for lang in Language::ALL {
            set_language(lang);
            let case = Case::new();
            let before = fs::read(&case.app.index_path).unwrap();
            let line = Draft { text: "Demo\u{2028}字".into(), ..draft(8) };
            let paragraph = Draft { text: "Demo 字\u{2029}".into(), ..draft(8) };
            open(&case, vec![line, paragraph, draft(8)], vec![Choice::Cancel]);
            let invalid = trf(Msg::WatermarkInvalidText, &[&MAX_TEXT]);
            assert_eq!(HELP.take(), [tr(Msg::WatermarkHelp).to_owned(), invalid.clone(), invalid]);
            assert!(PANELS.take().is_empty());
            finish_maintenance(&case.app);
            assert_eq!(PANELS.take().len(), 1);
            assert_eq!(SAMPLE.take().len(), 3 * 3 * 4);
            assert!(SAVE_PANELS.take().is_empty());
            assert_eq!(fs::read(&case.app.index_path).unwrap(), before);
            case.finish();
        }
    }

    #[test]
    fn no_matches_explains_the_failure_in_each_language_without_a_save_panel() {
        for lang in Language::ALL {
            set_language(lang);
            let case = Case::new();
            let edit = Draft { margin: "100".into(), ..draft(8) };
            open(&case, vec![edit], vec![Choice::Cancel]);
            finish_maintenance(&case.app);
            let panels = PANELS.take();
            assert_eq!(panels[0].0, Msg::WatermarkNoMatches.text(lang));
            assert!(panels[0].1.iter().all(|s| s.contains(Msg::WatermarkFit.text(lang))));
            assert!(SAMPLE.take().is_empty() && SAVE_PANELS.take().is_empty());
            case.finish();
        }
    }

    #[test]
    fn watermark_menu_and_decisions_match_all_three_guides() {
        let guide = fs::read_to_string("docs/history-keyboard.md").unwrap();
        let architecture = fs::read_to_string("ARCHITECTURE.md").unwrap();
        for (lang, section, readme) in [
            (Language::En, "English", Some("README.md")),
            (Language::ZhHans, "简体中文", Some("README.zh-CN.md")),
            (Language::ZhHant, "繁體中文", None),
        ] {
            let body = guide.split_once(&format!("## {section}\n")).unwrap().1.split("\n## ").next().unwrap();
            let menu = format!("**{} → {}**", Msg::HistoryOrganize.text(lang), Msg::HistoryWatermark.text(lang));
            assert!(architecture.contains(&menu));
            for label in std::iter::once(menu).chain(
                [Msg::WatermarkPreview, Msg::WatermarkBack, Msg::WatermarkCreate]
                    .map(|key| format!("**{}**", key.text(lang))),
            ) {
                assert!(body.contains(&label), "{label}");
                if let Some(file) = readme {
                    assert!(fs::read_to_string(file).unwrap().contains(&label), "{label}");
                }
            }
        }
    }
}
