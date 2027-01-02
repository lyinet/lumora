// Real history callbacks and on-disk index with only the native panel,
// Vision results and platform pixel conversions replaced.
mod mask {
    include!("mask_dialog.rs");

    pub(super) mod dialog {
        use super::*;
        thread_local! {
            pub(crate) static EDITS: RefCell<std::collections::VecDeque<Draft>> = RefCell::new(Default::default());
            pub(crate) static CHOICES: RefCell<Option<Vec<bool>>> = const { RefCell::new(None) };
            pub(crate) static CHANGES: RefCell<std::collections::VecDeque<fn(&mut [Edit]) -> bool>> = RefCell::new(Default::default());
            pub(crate) static ARCHIVE: Cell<bool> = const { Cell::new(false) };
            pub(crate) static PROMPTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
            pub(crate) static OVERLAYS: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
        }
        pub(super) fn edit(_: (), draft: &mut Draft, help: &str) -> Option<()> {
            PROMPTS.with(|p| p.borrow_mut().push(help.to_string()));
            *draft = EDITS.with(|d| d.borrow_mut().pop_front())?;
            Some(())
        }
        pub(super) fn show(
            _: (),
            title: &str,
            help: &str,
            rows: &[Row],
            selection: &mut Confirmation,
            edits: &mut [Edit],
        ) -> Result<Option<bool>, Error> {
            PROMPTS.with(|p| {
                let mut prompts = p.borrow_mut();
                prompts.extend([title.to_string(), help.to_string()]);
                for row in rows {
                    prompts.extend([row.title.clone(), row.detail.clone()]);
                    prompts.extend(row.labels.iter().cloned());
                    assert_eq!(row.size, (16, 12));
                    OVERLAYS.with(|v| v.borrow_mut().push(row.thumbnail.2.clone()));
                }
            });
            if let Some(change) = CHANGES.with(|q| q.borrow_mut().pop_front()) {
                return Ok(Some(change(edits)));
            }
            let Some(checked) = CHOICES.take() else { return Ok(None) };
            assert_eq!(checked.len(), selection.checked.len());
            selection.checked = checked;
            if ARCHIVE.take() {
                selection.archive = true;
            }
            Ok(Some(true))
        }
    }
}

mod mask_pixels {
    pub use super::long_pixels::{bgra_pixels, decode_image};

    pub fn from_bgra(w: usize, h: usize, pixels: &[u8]) -> Result<(usize, usize, Vec<u8>), ()> {
        Ok((w, h, pixels.to_vec()))
    }
    pub fn png_bytes(image: &(usize, usize, Vec<u8>), _: f64) -> Result<Vec<u8>, ()> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, image.0 as u32, image.1 as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let rgb: Vec<_> = image.2.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        writer.write_image_data(&rgb).unwrap();
        writer.finish().unwrap();
        Ok(bytes)
    }
}

mod mask_ocr {
    use super::*;
    use lumora_core::ocr::TextBox;

    thread_local! {
        pub(crate) static BOXES: RefCell<std::collections::VecDeque<Option<Vec<TextBox>>>> = RefCell::new(Default::default());
    }

    pub fn recognize_boxes_sync(_: &(usize, usize, Vec<u8>)) -> Result<Vec<TextBox>, ()> {
        BOXES.with(|q| q.borrow_mut().pop_front().expect("unexpected scan")).ok_or(())
    }
}

mod history_mask {
    use super::*;
    use lumora_core::{history::mask::Draft, ocr::TextBox, Rect};
    use mask::dialog::{ARCHIVE, CHANGES, CHOICES, EDITS, OVERLAYS, PROMPTS};
    use std::fs;

    fn fixture() -> (Rc<App>, Rc<State>, PathBuf) {
        let (app, s) = tag_window(0, false);
        let dir = app.index_path.parent().unwrap().to_owned();
        let mut items = Vec::new();
        for i in 0..3 {
            let path = dir.join(format!("scan-{i}.png"));
            let pixels = [10, 20, 90 + i, 255].repeat(16 * 12);
            fs::write(&path, mask_pixels::png_bytes(&(16, 12, pixels), 1.).unwrap()).unwrap();
            let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
            row.created_at = MIDNIGHT - u64::from(i);
            row.ocr_text = Some("synthetic cached text".into());
            row.favorite = i == 0;
            row.tags.insert("fixture".into());
            if i == 0 {
                let doc = path.with_extension("lumora");
                fs::write(&doc, b"synthetic document").unwrap();
                row.document = Some(doc);
            }
            items.push(row);
        }
        maintenance_rows(&app, items);
        app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().save(&app.index_path).unwrap();
        app.relabel_history();
        s.select_all(true);
        PROMPTS.take();
        OVERLAYS.take();
        CHANGES.take();
        CHOICES.take();
        ARCHIVE.take();
        SAVE_PANELS.take();
        SAVE_TO.take();
        EDITS.set(
            [
                Draft { pattern: "[".into(), ..Draft::default() },
                Draft { keywords: "演示".into(), pattern: r"REF-\d+".into(), ..Draft::default() },
            ]
            .into(),
        );
        let hit = |value| Some(vec![TextBox::new(value, Rect::new(3., 2., 7., 4.))]);
        mask_ocr::BOXES.set([hit("demo@example.invalid"), hit("演示 REF-001"), hit("clean")].into());
        (app, s, dir)
    }

    fn cleanup(app: &App, dir: &Path) {
        assert!(WORK.take().is_empty() && MAIN.take().is_empty());
        assert!(!app.history.borrow().mask_running);
        for i in 0..3 {
            fs::remove_file(dir.join(format!("scan-{i}.png"))).unwrap();
        }
        fs::remove_file(dir.join("scan-0.lumora")).unwrap();
        finish_tag_test(app);
    }

    #[test]
    fn guides_match_stitch_mask_and_restore_controls() {
        let guide = fs::read_to_string("docs/history-keyboard.md").unwrap();
        let architecture = fs::read_to_string("ARCHITECTURE.md").unwrap();
        for (lang, section, readme) in [
            (Language::En, "English", Some("README.md")),
            (Language::ZhHans, "简体中文", Some("README.zh-CN.md")),
            (Language::ZhHant, "繁體中文", None),
        ] {
            let text = guide.split_once(&format!("## {section}\n")).unwrap().1.split("\n## ").next().unwrap();
            let mut pages = vec![text.to_owned()];
            if let Some(file) = readme {
                pages.push(fs::read_to_string(file).unwrap());
            }
            for (menu, action) in [
                (Msg::HistoryOrganize, Msg::HistoryLongImage),
                (Msg::HistoryOrganize, Msg::HistoryMask),
                (Msg::HistoryOrganize, Msg::HistoryArchiveView),
                (Msg::HistoryArchiveLabel, Msg::HistoryArchiveRestore),
            ] {
                let route = format!("**{} → {}**", menu.text(lang), action.text(lang));
                assert!(architecture.contains(&route) && pages.iter().all(|s| s.contains(&route)), "{route}");
            }
            for key in [
                Msg::HistoryLongMove,
                Msg::HistoryLongReview,
                Msg::HistoryLongExport,
                Msg::HistoryMaskScan,
                Msg::HistoryMaskRefresh,
                Msg::HistoryMaskArchive,
                Msg::RedactPhone,
                Msg::RedactEmail,
                Msg::RedactIdCard,
                Msg::RedactBankCard,
                Msg::RedactApply,
                Msg::HistoryMaskFolder,
            ] {
                let label = format!("**{}**", key.text(lang));
                assert!(pages.iter().all(|s| s.contains(&label)), "{lang:?} {label}");
            }
            for token in ["2–64", "1–32", "0–4096", "#RRGGBB", "#FFFFFF", r"REF-\d+", "`10,20,80,30`", "Luhn"] {
                assert!(pages.iter().all(|s| s.contains(token)), "{lang:?} {token}");
            }
        }
    }

    #[test]
    fn localized_preview_masks_only_confirmed_pixels_and_restores_archived_originals() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, s, dir) = fixture();
            let original = HistoryIndex::load(&app.index_path).unwrap();
            let original_bytes = fs::read(&original.items[0].path).unwrap();
            CHOICES.set(Some(vec![true, true, false]));
            ARCHIVE.set(true);
            SAVE_TO.set(Some(dir.clone()));
            assert!(s.organize_menu.items.borrow().contains(&tr(Msg::HistoryMask).to_owned()));
            click_maintenance(&app, &s, Msg::HistoryMask);
            finish_maintenance(&app);
            assert_eq!(HistoryIndex::load(&app.index_path).unwrap(), original);
            let prompts = PROMPTS.take();
            assert_eq!(prompts[1], tr(Msg::HistoryMaskInvalid));
            assert_eq!(prompts[2], trf(Msg::HistoryMaskPreview, &[&2, &3, &2]));
            for key in [
                Msg::HistoryArchiveView,
                Msg::HistoryArchiveRestore,
                Msg::RedactEmail,
                Msg::HistoryMaskKeyword,
                Msg::HistoryMaskRegex,
            ] {
                assert!(prompts.iter().any(|p| p.contains(tr(key))), "{key:?}");
            }
            assert!(!prompts.join(" ").contains("example.invalid"));
            let overlays = OVERLAYS.take();
            assert_eq!(overlays.len(), 3);
            finish_maintenance(&app);
            assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryMaskDone));
            let saved = HistoryIndex::load(&app.index_path).unwrap();
            assert_eq!(saved.items.len(), 5);
            assert_eq!(saved.items, *app.history.borrow().snapshot);
            let folder = dir.join(tr(Msg::HistoryMaskFolder));
            assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
            for (i, overlay) in overlays.iter().take(2).enumerate() {
                let path = folder.join(format!("{:03}.png", i + 1));
                let copy = saved.get(&path).unwrap();
                assert_eq!(copy.dimensions(), Some((16, 12)));
                assert!(
                    copy.ocr_text.is_none() && copy.document.is_none() && copy.tags.is_empty() && copy.source.is_none()
                );
                let (_, _, rgb) = long_pixels::decode_image(&fs::read(&path).unwrap()).unwrap();
                for (pos, px) in rgb.chunks_exact(3).enumerate() {
                    let hit = (2..11).contains(&(pos % 16)) && (1..7).contains(&(pos / 16));
                    assert_eq!(&overlay[pos * 4..pos * 4 + 4] == [0, 0, 0, 255], hit);
                    assert_eq!(px, if hit { [0, 0, 0] } else { [90 + i as u8, 20, 10] });
                }
                assert!(saved.get(&original.items[i].path).unwrap().archived);
            }
            assert_eq!(saved.get(&original.items[2].path), Some(&original.items[2]));
            choose_organize(&s, Msg::HistoryArchiveView);
            assert_eq!(s.search.borrow().len(), 2);
            s.select_all(true);
            choose_organize(&s, Msg::HistoryArchiveRestore);
            dispatch_export(&app, &s);
            finish_maintenance(&app);
            let restored = HistoryIndex::load(&app.index_path).unwrap();
            for item in &original.items {
                assert_eq!(restored.get(&item.path), Some(item));
            }
            assert_eq!(fs::read(&original.items[0].path).unwrap(), original_bytes);
            assert_eq!(fs::read(dir.join("scan-0.lumora")).unwrap(), b"synthetic document");
            for name in ["001.png", "002.png"] {
                fs::remove_file(folder.join(name)).unwrap();
            }
            fs::remove_dir(folder).unwrap();
            cleanup(&app, &dir);
        }
    }

    #[test]
    fn individual_hits_and_manual_masks_require_a_fresh_preview_before_batch_commit() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, s, dir) = fixture();
            let original = HistoryIndex::load(&app.index_path).unwrap();
            let bytes: Vec<_> = original.items.iter().map(|r| fs::read(&r.path).unwrap()).collect();
            mask_ocr::BOXES.with(|q| {
                q.borrow_mut()[0] = Some(vec![
                    TextBox::new("demo@example.invalid", Rect::new(1., 1., 5., 2.)),
                    TextBox::new("4242 4242 4242 4242", Rect::new(9., 7., 5., 3.)),
                ]);
            });
            CHANGES.with(|steps| {
                let mut steps = steps.borrow_mut();
                steps.push_back(|edits| {
                    assert_eq!(edits[0].enabled, [true, true]);
                    edits[0].enabled[0] = false;
                    edits[2].manual = "15,11,2,1".into();
                    true
                });
                steps.push_back(|edits| {
                    assert!(!edits[0].enabled[0]);
                    edits[2].manual = "0,1,2,4;15,11,1,1".into();
                    true
                });
            });
            CHOICES.set(Some(vec![true, false, true]));
            SAVE_TO.set(Some(dir.clone()));
            click_maintenance(&app, &s, Msg::HistoryMask);
            finish_maintenance(&app);
            let prompts = PROMPTS.take();
            assert!(prompts.contains(&trf(Msg::HistoryMaskAreaInvalid, &[&3])));
            assert!(prompts.iter().any(|s| s.contains(tr(Msg::RedactBankCard))));
            assert!(!prompts.join(" ").contains("4242"));
            let frames = OVERLAYS.take();
            assert_eq!(frames.len(), 9);
            assert_eq!(&frames[0..3], &frames[3..6], "invalid batch must preserve every mask");
            assert_ne!(frames[0], frames[6]);
            assert_ne!(frames[2], frames[8]);
            let folder = dir.join(tr(Msg::HistoryMaskFolder));
            assert!(!folder.exists());
            assert_eq!(HistoryIndex::load(&app.index_path).unwrap(), original);
            finish_maintenance(&app);
            assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryMaskDone));
            let saved = HistoryIndex::load(&app.index_path).unwrap();
            assert_eq!(saved.items.len(), 5);
            assert_eq!(saved.items, *app.history.borrow().snapshot);
            assert!(!folder.join("002.png").exists());
            for (i, row) in original.items.iter().enumerate() {
                assert_eq!(saved.get(&row.path), Some(row));
                assert_eq!(fs::read(&row.path).unwrap(), bytes[i]);
            }
            assert_eq!(fs::read(dir.join("scan-0.lumora")).unwrap(), b"synthetic document");
            for i in [0, 2] {
                let path = folder.join(format!("{:03}.png", i + 1));
                let copy = saved.get(&path).unwrap();
                assert!(copy.ocr_text.is_none() && copy.tags.is_empty() && copy.document.is_none());
                let (w, h, rgb) = long_pixels::decode_image(&fs::read(&path).unwrap()).unwrap();
                assert_eq!((w, h), (16, 12));
                for (pos, px) in rgb.chunks_exact(3).enumerate() {
                    let (x, y) = (pos % 16, pos / 16);
                    let black = if i == 0 {
                        (8..15).contains(&x) && (6..11).contains(&y)
                    } else {
                        (x < 2 && (1..5).contains(&y)) || (x, y) == (15, 11)
                    };
                    assert_eq!(px, if black { [0, 0, 0] } else { [90 + i as u8, 20, 10] });
                    assert_eq!(&frames[6 + i][pos * 4..pos * 4 + 4], &[px[2], px[1], px[0], 255]);
                }
                fs::remove_file(path).unwrap();
            }
            fs::remove_dir(folder).unwrap();
            cleanup(&app, &dir);
        }
    }

    #[test]
    fn zero_hits_allow_manual_review_and_empty_or_cancelled_edits_never_publish() {
        for mode in ["manual", "cancel", "none", "disabled"] {
            let (app, s, dir) = fixture();
            let before = fs::read(&app.index_path).unwrap();
            if mode != "disabled" {
                mask_ocr::BOXES.set([Some(vec![]), Some(vec![]), Some(vec![])].into());
            }
            if mode == "disabled" {
                CHANGES.with(|q| {
                    q.borrow_mut().push_back(|edits| {
                        for edit in edits {
                            edit.enabled.fill(false);
                        }
                        false
                    })
                });
            } else if mode != "none" {
                CHANGES.with(|q| {
                    q.borrow_mut().push_back(|edits| {
                        edits[1].manual =
                            lumora_core::history::mask::drag_area((16, 12), (0.5, 0.5), (0., 0.)).unwrap();
                        true
                    })
                });
            }
            if mode != "cancel" {
                CHOICES.set(Some(vec![true; 3]));
            }
            SAVE_TO.set(Some(dir.clone()));
            click_maintenance(&app, &s, Msg::HistoryMask);
            finish_maintenance(&app);
            assert!(PROMPTS.take().iter().any(|p| p.contains(tr(Msg::HistoryMaskNone))));
            let folder = dir.join(tr(Msg::HistoryMaskFolder));
            assert!(!folder.exists());
            assert_eq!(fs::read(&app.index_path).unwrap(), before);
            if mode == "manual" {
                finish_maintenance(&app);
                let path = folder.join("002.png");
                assert!(HistoryIndex::load(&app.index_path).unwrap().get(&path).is_some());
                let (_, _, rgb) = long_pixels::decode_image(&fs::read(&path).unwrap()).unwrap();
                assert_eq!(rgb.chunks_exact(3).filter(|p| *p == [0, 0, 0]).count(), 48);
                fs::remove_file(path).unwrap();
                fs::remove_dir(folder).unwrap();
            } else {
                assert!(SAVE_PANELS.take().is_empty());
                assert!(app.notices.take().is_empty());
            }
            cleanup(&app, &dir);
        }
    }

    #[test]
    fn cancel_failed_scan_stale_source_and_index_conflict_keep_originals() {
        for fault in ["cancel", "scan", "stale", "disk", "closed", "empty"] {
            let (app, s, dir) = fixture();
            CHOICES.set(None);
            if fault == "scan" {
                mask_ocr::BOXES.with(|q| q.borrow_mut()[1] = None);
            }
            if fault == "empty" {
                mask_ocr::BOXES.set([Some(vec![]), Some(vec![]), Some(vec![])].into());
            }
            let confirmed = matches!(fault, "disk" | "stale");
            if confirmed {
                CHOICES.set(Some(vec![true, true, false]));
                SAVE_TO.set(Some(dir.clone()));
            }
            let rev = app.history.borrow().snapshot_revision;
            click_maintenance(&app, &s, Msg::HistoryMask);
            if fault == "closed" {
                app.history.borrow_mut().close_window();
            }
            finish_maintenance(&app);
            if fault == "stale" {
                fs::write(dir.join("scan-1.png"), b"changed").unwrap();
            }
            if fault == "disk" {
                fs::write(&app.index_path, b"unexpected index").unwrap();
            }
            let before = fs::read(&app.index_path).unwrap();
            if confirmed {
                finish_maintenance(&app);
            }
            assert_eq!(fs::read(&app.index_path).unwrap(), before);
            assert_eq!(app.history.borrow().snapshot_revision, rev);
            assert!(app.history.borrow().snapshot.iter().all(|r| !r.archived));
            assert!(app.notices.take().is_empty());
            assert!(!dir.join(tr(Msg::HistoryMaskFolder)).exists());
            let expected = match fault {
                "scan" => Some(Msg::HistoryMaskFailed),
                "disk" | "stale" => Some(Msg::HistoryMaskChanged),
                _ => None,
            };
            assert_eq!(app.warnings.take(), expected.into_iter().map(tr).collect::<Vec<_>>(), "{fault}");
            cleanup(&app, &dir);
        }
    }
}
