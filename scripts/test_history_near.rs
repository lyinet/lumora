// The production review queue reads small, synthetic BGRA fixtures here.
// The only file moves allowed by this harness stay in the case directory.
use near_mock::Thumbnailer;

mod near_mock {
    use super::*;
    use history::duplicates::TrashMove;

    thread_local! {
        pub static EXPECT_REFRESH: Cell<bool> = const { Cell::new(false) };
    }

    pub struct Thumbnailer;
    impl Thumbnailer {
        pub fn new(size: u32) -> Self {
            assert!([144, 204, 272, 1080].contains(&size));
            Self
        }
        pub fn file(&self, path: &Path) -> Option<Vec<u8>> {
            std::fs::read(path).ok()
        }
    }

    pub fn bgra_pixels(data: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
        Some((18, 16, data.get(..18 * 16 * 4)?.to_vec()))
    }

    pub fn trash_with_receipt(path: &Path) -> TrashMove {
        assert!(path.starts_with(std::env::temp_dir()));
        let dest = path.with_extension(if path.extension().is_some_and(|s| s == "lumora") {
            "synthetic-doc-trash"
        } else {
            "synthetic-trash"
        });
        assert!(!dest.exists());
        std::fs::rename(path, &dest).unwrap();
        TrashMove::Moved(Some(dest))
    }

    pub fn move_to_trash(_: &Path) -> bool {
        panic!("visual review must request a recoverable move");
    }
}

mod near_dialog {
    use super::*;
    use history::duplicates::{CleanupBatch, Group, Plan, Report};
    include!("near_labels.rs");

    thread_local! {
        pub static ANSWERS: RefCell<std::collections::VecDeque<Choice>> = RefCell::new(Default::default());
        pub static PREVIEWS: RefCell<Vec<(String, Vec<(usize, String)>)>> = RefCell::new(Vec::new());
        pub static CONFIRM: Cell<bool> = const { Cell::new(false) };
        pub static TARGETS: RefCell<Vec<String>> = RefCell::new(Vec::new());
        pub static MESSAGE: Cell<Option<Msg>> = const { Cell::new(None) };
        pub static RESTORED: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
        pub static CLEANED: Cell<Option<usize>> = const { Cell::new(None) };
        pub static IMMEDIATE: Cell<bool> = const { Cell::new(false) };
        pub static UNDO: Cell<bool> = const { Cell::new(false) };
        pub static RESTORE_PATHS: RefCell<Vec<String>> = RefCell::default();
    }

    pub fn review(_: (), g: &Group, i: usize, total: usize, images: &[Option<Vec<u8>>]) -> Choice {
        assert_eq!(images.len(), g.members().len());
        assert!(images.iter().all(Option::is_some));
        assert!(i <= total);
        PREVIEWS.with(|p| p.borrow_mut().push((guidance(g), suggestions(g))));
        ANSWERS.with(|answers| answers.borrow_mut().pop_front().unwrap())
    }
    pub fn message(_: (), key: Msg) {
        MESSAGE.set(Some(key));
    }
    pub fn confirm(_: (), plan: &Plan, _: bool) -> bool {
        TARGETS.replace(plan.targets().map(HistoryItem::file_name).collect());
        CONFIRM.replace(false)
    }
    pub fn cleanup_result(_: (), count: usize) -> bool {
        CLEANED.set(Some(count));
        IMMEDIATE.replace(false)
    }
    pub fn confirm_undo(_: (), batch: &CleanupBatch) -> bool {
        RESTORE_PATHS.replace(batch.items().map(HistoryItem::file_name).collect());
        UNDO.replace(false)
    }
    pub fn result(_: (), report: &Report, saved: bool, count: usize) -> bool {
        assert!(saved && report.failures.is_empty());
        assert_eq!((report.moved, count), (1, 1));
        true
    }
    pub fn restored(_: (), count: usize, total: usize, saved: bool) {
        assert!(saved);
        RESTORED.set(Some((count, total)));
    }
}

mod history_near {
    use super::near_dialog::*;
    use super::*;
    use std::fs;

    fn fixture() -> (Rc<App>, Rc<State>, HistoryIndex) {
        let (app, s) = tag_window(0, false);
        let mut rows = Vec::new();
        for (i, name) in ["fav", "latest", "large", "leave", "other1", "other2"].into_iter().enumerate() {
            let path = app.index_path.with_file_name(format!("{name}.png"));
            let mut pixels = Vec::new();
            for y in 0..16 {
                for x in 0..18 {
                    let v = if (x < 9) ^ (y < 8) ^ (i >= 4) { 180 } else { 10 } + i as u8;
                    pixels.extend_from_slice(&[v, v, v, 255]);
                }
            }
            if name == "large" {
                pixels.extend_from_slice(b"extra synthetic file bytes");
            }
            fs::write(&path, pixels).unwrap();
            let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
            row.created_at = [4, 9, 8, 6, 3, 1][i];
            row.favorite = i == 0;
            row.details.note = name.into();
            rows.push(row);
        }
        let mut original = HistoryIndex::default();
        original.items = rows;
        original.sort();
        original.save(&app.index_path).unwrap();
        maintenance_rows(&app, original.items.clone());
        app.relabel_history();
        s.update_query("other1");
        assert_eq!(s.search.borrow().len(), 1);
        (app, s, original)
    }

    fn cleanup(app: &App, original: HistoryIndex) {
        assert!(!app.history.borrow().cleanup_running);
        assert!(!near_mock::EXPECT_REFRESH.get());
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap(), original);
        for row in original.items {
            fs::remove_file(row.path).unwrap();
        }
        finish_tag_test(app);
    }

    #[test]
    fn menu_reviews_hidden_groups_checks_one_and_restores_files_and_index() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, s, original) = fixture();
            assert!(s.organize_menu.items.borrow().contains(&tr(Msg::HistoryNear).to_owned()));
            ANSWERS.replace([Choice::Checked(2, vec![true, true, true, false]), Choice::Skip].into());
            CONFIRM.set(true);
            click_maintenance(&app, &s, Msg::HistoryNear);
            assert!(!s.duplicates.enabled.get());
            finish_maintenance(&app);
            finish_maintenance(&app);
            let previews = PREVIEWS.take();
            assert_eq!(previews.len(), 2);
            assert!(previews[0].0.contains(&trf(Msg::HistoryNearScore, &[&100])));
            assert!(previews[0].0.contains(&trf(Msg::HistoryNearRule, &[&1])));
            for (i, key) in [Msg::HistoryNearFavorite, Msg::HistoryDuplicatesNewest, Msg::HistoryNearLargest]
                .into_iter()
                .enumerate()
            {
                assert_eq!(previews[0].1[i], (i, trf(key, &[&(i + 1)])));
            }
            assert_eq!(previews[1].1.len(), 2);
            assert_eq!(TARGETS.take(), ["latest.png"]);
            let path = app.index_path.with_file_name("latest.png");
            assert!(path.exists());
            finish_maintenance(&app);
            assert!(!path.exists());
            assert!(HistoryIndex::load(&app.index_path).unwrap().get(&path).is_none());
            near_mock::EXPECT_REFRESH.set(true);
            finish_maintenance(&app);
            assert_eq!(RESTORED.take(), Some((1, 1)));
            assert_eq!(fs::read(path).unwrap().len(), 18 * 16 * 4);
            assert!(s.duplicates.enabled.get());
            cleanup(&app, original);
        }
    }

    #[test]
    fn cancelled_group_empty_selection_and_declined_batch_leave_files_alone() {
        for last in [Choice::Cancel, Choice::Skip, Choice::Checked(0, vec![false; 2])] {
            let (app, s, original) = fixture();
            let empty = matches!(last, Choice::Checked(..));
            let cancel = matches!(last, Choice::Cancel);
            ANSWERS.replace([Choice::Checked(0, vec![false, !empty, false, false]), last].into());
            click_maintenance(&app, &s, Msg::HistoryNear);
            finish_maintenance(&app);
            finish_maintenance(&app);
            assert_eq!(MESSAGE.take(), empty.then_some(Msg::HistoryDuplicatesNoTargets));
            assert_eq!(TARGETS.take().is_empty(), empty || cancel);
            cleanup(&app, original);
        }
    }

    #[test]
    fn separate_find_duplicates_button_keeps_the_byte_match_review() {
        let (app, _) = tag_window(0, false);
        let mut index = HistoryIndex::default();
        for name in ["a.png", "b.png"] {
            let path = app.index_path.with_file_name(name);
            fs::write(&path, b"identical synthetic bytes").unwrap();
            let meta = FileMeta::of(&path).unwrap();
            index.items.push(HistoryItem::new(path, ItemKind::Screenshot, meta));
        }
        index.sort();
        index.save(&app.index_path).unwrap();
        maintenance_rows(&app, index.items.clone());
        ANSWERS.replace([Choice::Keep(0)].into());
        app.history_find_duplicates(false);
        finish_maintenance(&app);
        let previews = PREVIEWS.take();
        assert_eq!(previews.len(), 1);
        assert!(previews[0].0.contains(tr(Msg::HistoryDuplicatesExact)));
        assert_eq!(previews[0].1.len(), 1);
        assert_eq!(TARGETS.take().len(), 1);
        cleanup(&app, index);
    }

    #[test]
    fn actual_menu_titles_and_buttons_match_all_guides() {
        let guide = fs::read_to_string("docs/history-keyboard.md").unwrap();
        for (lang, heading, path) in [
            (Language::En, "English", Some("README.md")),
            (Language::ZhHans, "简体中文", Some("README.zh-CN.md")),
            (Language::ZhHant, "繁體中文", None),
        ] {
            let segment = guide.split_once(&format!("## {heading}\n")).unwrap().1.split("\n## ").next().unwrap();
            let readme = path.map(|p| fs::read_to_string(p).unwrap());
            for doc in std::iter::once(segment).chain(readme.as_deref()) {
                for key in [Msg::HistoryTable, Msg::HistoryNear] {
                    let menu = format!("**{} → {}**", Msg::HistoryOrganize.text(lang), key.text(lang));
                    assert!(doc.contains(&menu), "{menu}");
                }
                for key in [
                    Msg::HistoryTableTitle,
                    Msg::HistoryTableTsv,
                    Msg::HistoryTableMarkdown,
                    Msg::HistoryTableCopy,
                    Msg::HistoryNearUse,
                    Msg::HistoryDuplicatesSkip,
                    Msg::HistoryMoveToTrash,
                ] {
                    assert!(doc.contains(&format!("**{}**", key.text(lang))), "{key:?} {lang:?}");
                }
                let undo = Msg::HistoryNearUndo.text(lang).split(['(', '（']).next().unwrap().trim();
                assert!(doc.contains(&format!("**{undo}**")));
            }
        }
    }
}
