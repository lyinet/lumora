// Included by test_history_overview.sh. Only AppKit, Vision and system I/O
// are simulated. Each test uses a private settings directory.
use lumora_ui::toast::ToastKind;

impl App {
    fn show_text_result(&self, text: &str, _: Vec<lumora_core::ocr::TextBox>, status: Msg) {
        ocr_rules::PANEL.with(|p| p.replace(Some((text.into(), status))));
    }
}

pub mod ocr_rules {
    use crate::lumora_capture;
    use lumora_core::ocr_rules::{Draft, Rule};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::fs;
    use std::path::PathBuf;
    use std::rc::Rc;

    type MainThreadMarker = ();
    include!("ocr_rules_flow.rs");

    type Step = Box<dyn FnOnce(&mut Draft, usize, Option<&str>) -> Edit>;
    thread_local! {
        static STEPS: RefCell<VecDeque<Step>> = RefCell::new(VecDeque::new());
        static ERROR: RefCell<Option<String>> = RefCell::new(None);
        static REVIEW: RefCell<Option<(String, String, bool)>> = RefCell::new(None);
        static ANSWER: RefCell<Option<Choice>> = RefCell::new(None);
        static DURING: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
        pub(super) static PANEL: RefCell<Option<(String, Msg)>> = RefCell::new(None);
    }

    mod dialog {
        use super::*;
        pub(super) fn table(_: (), d: &mut Draft, focus: usize, warning: Option<&str>) -> Edit {
            STEPS.with(|s| s.borrow_mut().pop_front().expect("unexpected table"))(d, focus, warning)
        }
        pub(super) fn error(_: (), detail: &str) {
            ERROR.with(|e| e.replace(Some(detail.to_owned())));
        }
        pub(super) fn review(_: (), summary: &str, diff: &str, apply: bool) -> Choice {
            REVIEW.with(|r| r.replace(Some((summary.into(), diff.into(), apply))));
            if let Some(action) = DURING.with(|f| f.take()) {
                action();
            }
            ANSWER.with(|a| a.take().expect("unexpected OCR dialog"))
        }
    }

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(name);
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn settings(&self) -> PathBuf {
            self.0.join("settings.toml")
        }
        fn rules(&self) -> PathBuf {
            self.0.join(FILE_NAME)
        }
        fn set(&self, rows: Vec<Rule>) {
            let path = self.rules();
            Draft(rows).validate().unwrap().save(&path, &Rules::load(&path).unwrap()).unwrap();
        }
        fn app(&self) -> Rc<crate::App> {
            Rc::new(crate::App { settings_path: Some(self.settings()), ..Default::default() })
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn rule(find: &str, replace: &str) -> Rule {
        Rule { enabled: true, find: find.into(), replace: replace.into() }
    }
    fn step(f: impl FnOnce(&mut Draft, usize, Option<&str>) -> Edit + 'static) {
        STEPS.with(|s| s.borrow_mut().push_back(Box::new(f)));
    }
    fn answer(c: Choice) {
        ANSWER.with(|a| a.replace(Some(c)));
    }
    fn writes() -> Vec<String> {
        crate::WRITES.with(|w| w.take())
    }

    #[test]
    fn editor_validates_conflicts_and_keeps_cancelled_or_stale_edits_off_disk() {
        let f = Fixture::new("ocr-editor");
        let settings = f.settings();
        fs::write(&settings, "synthetic settings").unwrap();
        let open = || edit((), Some(&settings));
        step(|d, _, _| {
            assert!(d.0.is_empty());
            Edit::Add
        });
        step(|_, _, _| Edit::Save);
        step(|d, i, warning| {
            assert_eq!(warning, Some(message(Error::Invalid(1)).as_str()));
            d.0[i] = rule("rn", "m");
            Edit::Add
        });
        step(|d, i, _| {
            d.0[i] = rule("rn", "M");
            Edit::Save
        });
        step(|d, i, warning| {
            assert_eq!(warning, Some(message(Error::Duplicate(1, 2)).as_str()));
            d.0[i].find = "m".into();
            Edit::Move(i, 0)
        });
        step(|d, i, _| {
            d.0[i].enabled = false;
            Edit::Save
        });
        open();
        let saved = Rules::load(&f.rules()).unwrap();
        assert_eq!(saved.draft().0[0].find, "m");
        assert!(!saved.draft().0[0].enabled);
        assert_eq!(saved.preview("rn m").unwrap().text, "m m");
        step(|_, _, _| Edit::Delete(1));
        step(|d, _, _| {
            assert_eq!(d.0.len(), 1);
            Edit::Cancel
        });
        open();
        assert_eq!(Rules::load(&f.rules()).unwrap(), saved);
        let path = f.rules();
        step(move |_, _, _| {
            Rules::default().save(&path, &saved).unwrap();
            Edit::Save
        });
        open();
        assert_eq!(ERROR.with(|e| e.take()).unwrap(), tr(Msg::OcrRulesChanged));
        assert!(!Rules::load(&f.rules()).unwrap().active());
        assert_eq!(fs::read_to_string(settings).unwrap(), "synthetic settings");
    }

    #[test]
    fn review_explains_no_change_blank_invalid_and_large_results_in_all_languages() {
        let f = Fixture::new("ocr-preview");
        let settings = f.settings();
        let choose_text = |text: &str| choose((), Some(&settings), text).map(Cow::into_owned);
        assert_eq!(choose_text("raw").as_deref(), Some("raw"));
        assert_eq!(choose_text("  "), None);
        f.set(vec![Rule { enabled: false, ..rule("A", "B") }]);
        assert_eq!(choose_text("A").as_deref(), Some("A"));
        f.set(vec![rule("A", "")]);
        for lang in crate::Language::ALL {
            crate::set_language(lang);
            for (text, key) in [("a", Msg::OcrRulesUnchanged), ("A", Msg::OcrRulesBlank)] {
                answer(Choice::Original);
                assert_eq!(choose_text(text).as_deref(), Some(text));
                let (summary, _, apply) = REVIEW.with(|r| r.take()).unwrap();
                assert!(summary.contains(tr(key)) && !apply);
            }
            answer(Choice::Cancel);
            assert_eq!(choose_text(&"A".repeat(1_048_577)), None);
            assert_eq!(REVIEW.with(|r| r.take()).unwrap(), (tr(Msg::OcrRulesTooLarge).into(), String::new(), false));
        }
        fs::write(f.rules(), "invalid").unwrap();
        edit((), Some(&settings));
        assert_eq!(ERROR.with(|e| e.take()).unwrap(), tr(Msg::OcrRulesReadFailed));
        answer(Choice::Original);
        assert_eq!(choose_text("raw").as_deref(), Some("raw"));
        assert_eq!(fs::read_to_string(f.rules()).unwrap(), "invalid");
    }

    mod panel {
        use super::*;
        use std::cell::Cell;
        struct Sheet;
        impl Sheet {
            fn copy_and_report(&self, text: &str) {
                assert!(lumora_capture::clipboard::copy_text(text));
            }
        }
        struct State {
            text: RefCell<String>,
            settings_path: Option<PathBuf>,
            mtm: (),
            sheet: Sheet,
            open: Cell<bool>,
        }
        include!("ocr_panel_copy.rs");
        pub(super) fn copy(path: PathBuf, text: &str) {
            State::copy_text(&Rc::new(State {
                text: RefCell::new(text.into()),
                settings_path: Some(path),
                mtm: (),
                sheet: Sheet,
                open: Cell::new(true),
            }));
        }
    }

    #[test]
    fn capture_and_panel_copy_exact_reviewed_text_without_mutating_recognition() {
        let f = Fixture::new("ocr-capture");
        let app = f.app();
        f.set(vec![rule("rn", "m"), rule("m", "M")]);
        let original = "rn rn\n原文";
        for lang in crate::Language::ALL {
            crate::set_language(lang);
            answer(Choice::Corrected);
            app.copy_recognition(original, vec![]);
            assert_eq!(writes(), ["M M\n原文"]);
            let (summary, diff, apply) = REVIEW.with(|r| r.take()).unwrap();
            assert!(summary.starts_with(&trf(Msg::OcrRulesCounts, &[&2, &4, &1])));
            assert!(!summary.contains('{') && apply);
            assert_eq!(diff, "− 1  rn rn\n+ 1  M M\n\n");
            assert_eq!(PANEL.with(|p| p.take()).unwrap(), (original.into(), Msg::OcrRulesCopied));
            answer(Choice::Cancel);
            app.copy_recognition(original, vec![]);
            assert!(writes().is_empty() && PANEL.with(|p| p.take()).is_none());
            answer(Choice::Original);
            panel::copy(f.settings(), original);
            assert_eq!(writes(), [original]);
            answer(Choice::Corrected);
            panel::copy(f.settings(), original);
            assert_eq!(writes(), ["M M\n原文"]);
        }
        answer(Choice::Corrected);
        crate::FAIL_WRITE.with(|v| v.set(true));
        app.copy_recognition(original, vec![]);
        crate::FAIL_WRITE.with(|v| v.set(false));
        assert!(writes().is_empty());
        assert_eq!(PANEL.with(|p| p.take()).unwrap(), (original.into(), Msg::TextCopyFailed));
    }

    #[test]
    fn history_single_and_results_recheck_clipboard_and_newer_requests_after_review() {
        use crate::{
            deliver, finish_work, FileMeta, HistoryIndex, HistoryItem, HistoryTimeRange, HistoryWindow, ItemKind,
        };
        let f = Fixture::new("ocr-history");
        let app = f.app();
        f.set(vec![rule("rn", "m")]);
        let path = f.0.join("synthetic.png");
        fs::write(&path, "synthetic").unwrap();
        let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
        row.ocr_text = Some("rn".into());
        let mut index = HistoryIndex::default();
        index.items = vec![row.clone()];
        app.history.borrow().index.lock().unwrap().index = Some(index);
        app.history.borrow_mut().snapshot = Rc::new(vec![row]);
        let single = || {
            app.dispatch_text(crate::State::copy_text_action(path.clone()));
            finish_work();
            deliver(&app, 0);
        };
        answer(Choice::Corrected);
        single();
        assert_eq!(writes(), ["m"]);
        assert_eq!(
            app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().items[0].ocr_text.as_deref(),
            Some("rn")
        );
        answer(Choice::Corrected);
        DURING.with(|c| {
            c.replace(Some(Box::new(|| {
                lumora_capture::clipboard::copy_text("newer");
            })))
        });
        single();
        assert_eq!(writes(), ["newer"]);
        let s = crate::window(HistoryTimeRange::All, &[]);
        let mut rows = crate::rows(&[crate::MIDNIGHT - 1, crate::MIDNIGHT - 2]);
        rows[0].ocr_text = Some("rn".into());
        rows[1].ocr_text = Some("字rn".into());
        HistoryWindow { state: s.clone() }.set_snapshot(Rc::new(rows), 0, 0);
        let results = || {
            s.copy_visible_text();
            app.dispatch_checked_copy(s.visible_text_event.take().unwrap());
            finish_work();
            deliver(&app, 0);
        };
        answer(Choice::Corrected);
        results();
        assert_eq!(writes(), ["m\n\n字m"]);
        answer(Choice::Original);
        results();
        assert_eq!(writes(), ["rn\n\n字rn"]);
        answer(Choice::Cancel);
        results();
        assert!(writes().is_empty());
        let newer = app.clone();
        DURING.with(|c| {
            c.replace(Some(Box::new(move || {
                newer.history.borrow_mut().copy_request += 1;
            })))
        });
        answer(Choice::Corrected);
        results();
        assert!(writes().is_empty());
    }
}
