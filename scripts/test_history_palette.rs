// Exercise the real history menu, worker, picker model, disk file and copy
// callback. AppKit events, the image API and pasteboard are synthetic.
mod history_palette {
    include!("palette_dialog.rs");
    use std::fs;

    mod dialog {
        use super::*;

        #[derive(Clone, Copy)]
        pub(super) enum Visit {
            Create,
            Reopen,
            ReadOnly,
            ContrastInput,
        }

        thread_local! {
            pub(super) static VISIT: Cell<Option<Visit>> = const { Cell::new(None) };
        }

        pub(super) fn run(_: (), mut p: Panel, copy: fn(&str) -> bool) -> Result<(), Msg> {
            let visit = VISIT.take().expect("unexpected picker");
            p.pick(0., 0.);
            assert_eq!(p.color.hex(), "#336699");
            p.step(1, 0);
            assert_eq!(p.color.hex(), "#FFFFFF");
            p.step(0, 1);
            assert_eq!(p.color.hex(), "#FF0000");
            p.step(1, 0);
            assert_eq!(p.position, (1, 1));
            p.pick(0., 0.);
            assert_eq!(p.image.loupe(0, 0).2[4 * (54 * 108 + 54)..][..4], [153, 102, 51, 255]);
            match visit {
                Visit::Create => {
                    assert!(p.palettes().is_empty());
                    for (format, text) in [
                        (Format::Hex, "#336699"),
                        (Format::Rgb, "rgb(51, 102, 153)"),
                        (Format::Hsl, "hsl(210, 50%, 40%)"),
                    ] {
                        assert_eq!(p.copy(format, copy), trf(Msg::HistoryPaletteCopied, &[&text]));
                    }
                    p.edit(Edit::Create("Ocean".into(), p.color)).unwrap();
                    p.pick(0.8, 0.8);
                    p.edit(Edit::Add(0, p.color)).unwrap();
                    assert_eq!(p.selected, Some(1));
                    p.pick(0.8, 0.1);
                    p.edit(Edit::Replace(0, 1, p.color)).unwrap();
                    p.edit(Edit::Rename(0, "浅海".into())).unwrap();
                    p.pick(0., 0.8);
                    p.edit(Edit::Create("Night".into(), p.color)).unwrap();
                    assert_eq!(p.active, 1);
                    p.switch(0);
                    assert_eq!(p.selected, None);
                    p.choose(Some(0));
                    assert!(!p.sampled);
                    assert_eq!(p.color.hex(), "#336699");
                }
                Visit::Reopen => {
                    assert_eq!(p.palettes().len(), 2);
                    assert_eq!(p.palette().unwrap().name, "浅海");
                    p.choose(Some(1));
                    let white = p.color.hex();
                    p.switch(1);
                    p.choose(Some(0));
                    let black = p.color.hex();
                    assert_eq!((&*white, &*black), ("#FFFFFF", "#000000"));
                    assert!(p.compare(&black, &white));
                    assert_eq!(p.report(), trf(Msg::HistoryPaletteRatio, &[&"21.00", &"AAA", &"AAA"]));
                    assert!(p.compare("#777", "#fff"));
                    assert_eq!(
                        p.report(),
                        trf(Msg::HistoryPaletteRatio, &[&"4.47", &tr(Msg::HistoryPaletteBelow), &"AA"])
                    );
                    assert!(!p.compare("##fff", "#000"));
                    p.edit(Edit::Delete(1)).unwrap();
                    p.edit(Edit::Remove(0, 1)).unwrap();
                    assert_eq!(p.active, 0);
                    assert_eq!(p.palette().unwrap().colors.len(), 1);
                }
                Visit::ContrastInput => {
                    assert!(p.compare("  #aBc ", " 123456 "));
                    assert_eq!((p.text.hex(), p.background.hex()), ("#AABBCC".into(), "#123456".into()));
                    let previous = (p.text, p.background);
                    for invalid in ["# #000", "# 000", "#\t123456", "#\u{00a0}#abc", "##123", "a b c"] {
                        for (text, bg) in [(invalid, "#fff"), ("#fff", invalid)] {
                            let accepted = p.compare(text, bg);
                            assert!(!accepted, "accepted {text:?} and {bg:?} as {}", p.report());
                            assert_eq!((p.text, p.background), previous);
                        }
                    }
                    assert!(p.compare("#000", "#FFFFFF"));
                    assert_eq!(p.report(), trf(Msg::HistoryPaletteRatio, &[&"21.00", &"AAA", &"AAA"]));
                }
                Visit::ReadOnly => {
                    assert!(p.library.is_none());
                    let fail = p.edit(Edit::Create("Draft".into(), p.color)).unwrap_err();
                    assert_eq!(reason(fail), tr(Msg::HistoryPaletteRead));
                    FAIL_WRITE.set(true);
                    assert_eq!(p.copy(Format::Hex, copy), tr(Msg::TextCopyFailed));
                    FAIL_WRITE.set(false);
                    assert_eq!(p.copy(Format::Hex, copy), trf(Msg::HistoryPaletteCopied, &[&"#336699"]));
                }
            }
            Ok(())
        }
    }

    use dialog::{Visit, VISIT};

    struct Case {
        app: Rc<App>,
        state: Rc<State>,
        path: PathBuf,
        library: PathBuf,
    }

    impl Case {
        fn new() -> Self {
            let (mut app, state) = tag_window(0, false);
            let path = app.index_path.with_file_name("pixels.png");
            let library = path.with_file_name(FILE_NAME);
            Rc::get_mut(&mut app).unwrap().settings_path = Some(path.with_file_name("synthetic-settings.json"));
            let mut enc = png::Encoder::new(fs::File::create(&path).unwrap(), 2, 2);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&[51, 102, 153, 255, 255, 255, 0, 0, 0, 255, 0, 0]).unwrap();
            writer.finish().unwrap();
            let item = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
            maintenance_rows(&app, vec![item]);
            app.relabel_history();
            state.select_all(true);
            WRITES.take();
            Self { app, state, path, library }
        }

        fn click(&self) {
            assert!(self.state.organize_menu.items.borrow().contains(&tr(Msg::HistoryPalette).into()));
            click_maintenance(&self.app, &self.state, Msg::HistoryPalette);
        }

        fn visit(&self, visit: Visit) {
            VISIT.set(Some(visit));
            self.click();
            finish_maintenance(&self.app);
            assert!(VISIT.take().is_none());
            assert!(!self.app.history.borrow().palette_running);
        }

        fn finish(self) {
            assert!(!self.app.settings_path.as_ref().unwrap().exists());
            if self.library.exists() {
                fs::remove_file(&self.library).unwrap();
            }
            fs::remove_file(&self.path).unwrap();
            assert!(MAIN.take().is_empty() && WORK.take().is_empty());
            finish_tag_test(&self.app);
        }
    }

    #[test]
    fn localized_picker_copies_three_formats_reopens_palettes_and_checks_two_colors() {
        for lang in Language::ALL {
            set_language(lang);
            let c = Case::new();
            let before = fs::read(&c.path).unwrap();
            c.visit(Visit::Create);
            assert_eq!(WRITES.take(), ["#336699", "rgb(51, 102, 153)", "hsl(210, 50%, 40%)"]);
            c.visit(Visit::Reopen);
            let library = Library::open(c.library.clone()).unwrap();
            assert_eq!(library.palettes(), [Palette { name: "浅海".into(), colors: vec![Rgb8::new(51, 102, 153)] }]);
            assert!(c.app.warnings.take().is_empty());
            assert_eq!(fs::read(&c.path).unwrap(), before);
            c.finish();
        }
    }

    #[test]
    fn contrast_rejects_split_hex_prefixes_without_changing_the_last_valid_pair() {
        for lang in Language::ALL {
            set_language(lang);
            let c = Case::new();
            c.visit(Visit::ContrastInput);
            assert!(!c.library.exists());
            assert!(WRITES.take().is_empty());
            c.finish();
        }
    }

    #[test]
    fn unreadable_library_is_preserved_and_clipboard_failure_is_reported() {
        let c = Case::new();
        fs::write(&c.library, b"unrecognized version").unwrap();
        c.visit(Visit::ReadOnly);
        assert_eq!(WRITES.take(), ["#336699"]);
        assert_eq!(fs::read(&c.library).unwrap(), b"unrecognized version");
        c.finish();
    }

    #[test]
    fn invalid_selection_busy_replacement_and_closed_window_do_not_open_picker() {
        let c = Case::new();
        c.state.select_all(false);
        c.click();
        assert_eq!(c.app.warnings.take(), [tr(Msg::HistoryPaletteSelect)]);
        c.state.select_all(true);
        c.click();
        c.click();
        assert_eq!(c.app.warnings.take(), [tr(Msg::ToastBusy)]);
        let replacement = c.path.with_file_name("replacement.png");
        fs::copy(&c.path, &replacement).unwrap();
        fs::rename(replacement, &c.path).unwrap();
        finish_maintenance(&c.app);
        assert_eq!(c.app.warnings.take(), [tr(Msg::HistoryPaletteChanged)]);
        assert!(!c.library.exists());
        c.finish();
        let c = Case::new();
        c.click();
        c.app.history.borrow_mut().close_window();
        finish_maintenance(&c.app);
        assert!(!c.app.history.borrow().palette_running && !c.library.exists());
        c.finish();
    }

    #[test]
    fn guides_use_current_comparison_and_palette_labels_in_each_language() {
        let guide = fs::read_to_string("docs/history-keyboard.md").unwrap();
        let architecture = fs::read_to_string("ARCHITECTURE.md").unwrap();
        for (language, section, readme) in [
            (Language::En, "English", Some("README.md")),
            (Language::ZhHans, "简体中文", Some("README.zh-CN.md")),
            (Language::ZhHant, "繁體中文", None),
        ] {
            let body = guide.split_once(&format!("## {section}\n")).unwrap().1.split("\n## ").next().unwrap();
            for key in [Msg::HistoryCollage, Msg::HistoryPalette] {
                let menu = format!("**{} → {}**", Msg::HistoryOrganize.text(language), key.text(language));
                assert!(body.contains(&menu) && architecture.contains(&menu), "{menu}");
                if let Some(file) = readme {
                    assert!(fs::read_to_string(file).unwrap().contains(&menu), "{menu}");
                }
            }
            for key in [
                Msg::HistoryCollageGrid,
                Msg::HistoryCollageHorizontal,
                Msg::HistoryCollageVertical,
                Msg::HistoryCollageFile,
                Msg::HistoryCollageCustom,
                Msg::HistoryCollageNone,
                Msg::HistoryLongExport,
                Msg::HistoryPaletteCopyHex,
                Msg::HistoryPaletteCopyRgb,
                Msg::HistoryPaletteCopyHsl,
                Msg::HistoryPaletteCheck,
                Msg::HistoryPaletteText,
                Msg::HistoryPaletteBackground,
                Msg::HistoryPaletteNew,
                Msg::HistoryPaletteRename,
                Msg::HistoryPaletteDelete,
                Msg::HistoryPaletteAdd,
                Msg::HistoryPaletteRemove,
                Msg::HistoryPaletteReplace,
            ] {
                assert!(body.contains(&format!("**{}**", key.text(language))), "{language:?} {key:?}");
            }
        }
    }
}
