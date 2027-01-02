// Substitute only the AppKit controls. Use production plans, callbacks,
// the preference queue, a private on-disk index and the real search state.
pub mod mock_archive {
    use super::*;
    use history::{ArchivePlan, ArchiveRules};
    thread_local! {
        pub static RULES: RefCell<Option<ArchiveRules>> = const { RefCell::new(None) };
        pub static APPLY: Cell<Option<bool>> = const { Cell::new(None) };
        pub static LAST: RefCell<Option<(usize,usize,bool,String)>> = const { RefCell::new(None) };
    }
    pub fn edit(_: (), _: &ArchiveRules) -> Option<ArchiveRules> {
        RULES.with(|r| r.take())
    }
    pub fn review(_: (), rules: &ArchiveRules, plan: ArchivePlan, automatic: bool) -> Option<ArchivePlan> {
        let text = archive_labels::preview_text(rules, &plan);
        assert!(!text.contains('{'));
        LAST.with(|v| v.replace(Some((plan.count(), plan.protected(), automatic, text))));
        match APPLY.take()? {
            true => Some(plan),
            false if !automatic => Some(ArchivePlan::save_only(rules.clone())),
            _ => None,
        }
    }
}

fn archive_setup(app: &Rc<App>, s: &Rc<State>, rules: history::ArchiveRules, apply: Option<bool>) {
    mock_archive::RULES.with(|v| v.replace(Some(rules)));
    mock_archive::APPLY.set(apply);
    choose_organize(s, Msg::HistoryArchiveRules);
    dispatch_export(app, s);
}

#[test]
fn history_archive_save_preview_automatic_confirmation_switch_and_restore() {
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(PAGE + 4, false);
        let rules = history::ArchiveRules::parse("", "alpha").unwrap();
        let count = (PAGE + 4) / 2;
        s.update_query("zero matches");
        archive_setup(&app, &s, rules.clone(), None);
        assert!(!app.index_path.exists());
        assert_eq!(app.history.borrow().pending_preferences, 0);
        let (matches, protected, automatic, _) = mock_archive::LAST.with(|v| v.take().unwrap());
        assert_eq!((matches, protected, automatic), (count, count - 1, false));
        archive_setup(&app, &s, rules.clone(), Some(false));
        finish_work();
        deliver(&app, 0);
        assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryArchiveSaved));
        let before = HistoryIndex::load(&app.index_path).unwrap();
        assert_eq!(before.archive_rules, rules);
        assert!(before.items.iter().all(|r| !r.archived));
        app.review_archive(before.archive_rules.clone(), true);
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap(), before);
        assert!(mock_archive::LAST.with(|v| v.take().unwrap().2));
        mock_archive::APPLY.set(Some(true));
        app.review_archive(before.archive_rules, true);
        finish_work();
        deliver(&app, 0);
        assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryArchiveDone));
        let after = HistoryIndex::load(&app.index_path).unwrap();
        assert!(after.items.iter().all(|r| r.archived != r.favorite));
        s.show_all_captures();
        assert_eq!(s.search.borrow().len(), count);
        assert!(s.search.borrow().iter().all(|r| r.favorite));
        choose_organize(&s, Msg::HistoryArchiveView);
        assert!(s.search.borrow().in_archive());
        assert!(s.organize_menu.items.borrow().iter().any(|v| v == tr(Msg::HistoryArchiveExit)));
        assert_eq!(s.search.borrow().len(), count);
        assert!(s.search.borrow().iter().all(|r| r.archived));
        choose_organize(&s, Msg::HistoryArchiveRestore);
        assert!(matches!(s.tag_event.take(), Some(HistoryAction::TagHint(Msg::HistoryArchiveCheck))));
        s.select_all(true);
        choose_organize(&s, Msg::HistoryArchiveRestore);
        dispatch_export(&app, &s);
        finish_work();
        deliver(&app, 0);
        assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryArchiveRestored));
        assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryArchiveEmpty));
        choose_organize(&s, Msg::HistoryArchiveView);
        assert!(!s.search.borrow().in_archive());
        assert_eq!(s.search.borrow().len(), PAGE + 4);
        assert!(HistoryIndex::load(&app.index_path).unwrap().items.iter().all(|r| !r.archived));
        finish_tag_test(&app);
    }
}

#[test]
fn history_archive_empty_disable_late_star_and_failed_save() {
    let rules = history::ArchiveRules::parse("1", "alpha").unwrap();
    let (app, s) = tag_window(0, false);
    choose_organize(&s, Msg::HistoryArchiveView);
    assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryArchiveEmpty));
    archive_setup(&app, &s, rules.clone(), Some(false));
    let (count, _, _, text) = mock_archive::LAST.with(|v| v.take().unwrap());
    assert_eq!(count, 0);
    assert!(text.contains(&trf(Msg::HistoryArchiveNone, &[&0])));
    finish_work();
    deliver(&app, 0);
    archive_setup(&app, &s, history::ArchiveRules::default(), Some(false));
    assert_eq!(mock_archive::LAST.with(|v| v.take().unwrap().3), tr(Msg::HistoryArchiveOff));
    finish_work();
    deliver(&app, 0);
    assert!(HistoryIndex::load(&app.index_path).unwrap().archive_rules.disabled());
    finish_tag_test(&app);

    for fail in [false, true] {
        let (app, s) = tag_window(2, fail);
        archive_setup(&app, &s, rules.clone(), Some(true));
        if !fail {
            app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items[1].favorite = true;
        }
        finish_work();
        deliver(&app, 0);
        let reason = if fail { Msg::HistoryArchiveFailed } else { Msg::HistoryArchiveChanged };
        assert_eq!(app.warnings.take(), [tr(reason)]);
        assert_eq!(app.history.borrow().snapshot_revision, 1);
        assert!(app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().items.iter().all(|r| !r.archived));
        finish_tag_test(&app);
    }
}

#[test]
fn history_archive_abc_readmes_match_localized_entry_points() {
    use lumora_core::i18n::LanguagePref;
    use std::io::{BufRead, BufReader};
    assert_eq!(LanguagePref::default().resolve(&["zh-TW"]), Language::En);
    for lang in Language::ALL {
        let label = |key: Msg| key.text(lang);
        let routes = [
            (Msg::ShapeStyle, Msg::TemplatePersonal),
            (Msg::HistoryOrganize, Msg::HistoryStatistics),
            (Msg::HistoryArchiveLabel, Msg::HistoryStatistics),
            (Msg::HistoryOrganize, Msg::HistoryExportNotes),
            (Msg::HistoryArchiveLabel, Msg::HistoryExportNotes),
            (Msg::HistoryOrganize, Msg::HistoryBackup),
            (Msg::HistoryOrganize, Msg::HistoryRestore),
            (Msg::HistoryOrganize, Msg::HistoryArchiveRules),
            (Msg::HistoryOrganize, Msg::HistoryArchiveView),
            (Msg::HistoryArchiveLabel, Msg::HistoryArchiveRestore),
            (Msg::HistoryArchiveLabel, Msg::HistoryArchiveExit),
        ];
        for msg in [Msg::HistorySearchHelp, Msg::HistoryTextOnlyHelp] {
            assert!(label(msg).contains("AND") && label(msg).contains("OR"));
        }
        assert!(label(Msg::HistoryBackupName).ends_with(".lumorabackup"));
        assert_ne!(label(Msg::HistoryArchiveEmpty), label(Msg::HistoryEmptyTitle));
        assert_ne!(label(Msg::HistoryBackupChanged), label(Msg::HistoryBackupRollback));
        let path = match lang {
            Language::En => "README.md",
            Language::ZhHans => "README.zh-CN.md",
            Language::ZhHant => continue,
        };
        let mut expected = routes.map(|(a, b)| format!("**{} → {}**", label(a), label(b))).to_vec();
        expected.extend(
            [
                Msg::HistoryArchiveSaveOnly,
                Msg::TemplateExport,
                Msg::TemplateImport,
                Msg::TemplateReview,
                Msg::TemplateConfirm,
                Msg::HistoryStatsClose,
                Msg::HistoryCancel,
                Msg::ExportPrompt,
                Msg::TemplateSkip,
                Msg::TemplateNumber,
                Msg::HistoryNotesReview,
                Msg::HistoryNotesConfirm,
                Msg::HistoryArchiveSaveAndApply,
                Msg::HistoryArchiveNext,
                Msg::HistoryRestoreMerge,
                Msg::HistoryRestoreReplace,
                Msg::HistoryTextOnly,
            ]
            .map(|msg| format!("**{}**", label(msg))),
        );
        expected.extend(["`AND`", "`OR`", "`.lumorabackup`"].map(String::from));
        for line in BufReader::new(std::fs::File::open(path).unwrap()).lines() {
            let line = line.unwrap();
            expected.retain(|needle| !line.contains(needle));
            if expected.is_empty() {
                break;
            }
        }
        assert!(expected.is_empty(), "{path} missing {expected:?}");
    }
}

// The two actions refer to the same file identities. Only the section of
// the first capture changes while the batch request awaits confirmation.
#[test]
fn history_archive_stale_template_batch_skips_only_the_moved_capture() {
    use mock_batch_templates::{PICK, RESULT};
    use std::fs;
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(0, false);
        let dir = app.index_path.parent().unwrap();
        let mut moved = package_item(dir, "moved.png", 2);
        moved.tags.insert("archive".into());
        moved.annotation_template = Some(AnnotationTemplate::red_arrow());
        let kept = package_item(dir, "kept.png", 1);
        let rows = vec![moved.clone(), kept.clone()];
        app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = rows.clone();
        app.history_loaded((rows, 1));
        s.select_all(true);
        let pending = click_preset(&s, 4);
        archive_setup(&app, &s, history::ArchiveRules::parse("", "archive").unwrap(), Some(true));
        finish_work();
        deliver(&app, 0);
        assert_eq!(s.search.borrow().len(), 1);
        assert!(HistoryIndex::load(&app.index_path).unwrap().get(&moved.path).unwrap().archived);

        PICK.set(Some(1));
        app.dispatch_preset(pending);
        deliver_template_page(&app);
        finish_work();
        deliver(&app, 0);
        let index = HistoryIndex::load(&app.index_path).unwrap();
        let saved = index.get(&moved.path).unwrap();
        assert!(saved.archived);
        assert_eq!(saved.annotation_template, moved.annotation_template, "stale batch overwrote the archived style");
        assert_eq!(index.get(&kept.path).unwrap().annotation_template, Some(AnnotationTemplate::blue_box()));
        let (summary, lines) = RESULT.with(|v| v.take().unwrap());
        assert_eq!(summary, trf(Msg::HistoryBatchSummary, &[&1, &0, &1]));
        assert!(lines[0].starts_with(tr(Msg::HistoryBatchChanged)));
        assert!(lines[1].starts_with(tr(Msg::HistoryBatchApplied)));

        // A fresh choice made inside the archive still applies there.
        choose_organize(&s, Msg::HistoryArchiveView);
        s.select_all(true);
        PICK.set(Some(2));
        app.dispatch_preset(click_preset(&s, 4));
        deliver_template_page(&app);
        finish_work();
        deliver(&app, 0);
        let index = HistoryIndex::load(&app.index_path).unwrap();
        assert_eq!(index.get(&moved.path).unwrap().annotation_template, Some(AnnotationTemplate::yellow_highlighter()));

        // A delayed clear from the archive must not wipe a restored row.
        let clear = click_preset(&s, 4);
        choose_organize(&s, Msg::HistoryArchiveRestore);
        dispatch_export(&app, &s);
        finish_work();
        deliver(&app, 0);
        let before = fs::read(&app.index_path).unwrap();
        let revision = app.history.borrow().snapshot_revision;
        PICK.set(Some(3));
        app.dispatch_preset(clear);
        deliver_template_page(&app);
        finish_work();
        deliver(&app, 0);
        assert_eq!(RESULT.with(|v| v.take().unwrap().0), trf(Msg::HistoryBatchSummary, &[&0, &0, &1]));
        assert_eq!(app.history.borrow().snapshot_revision, revision);
        assert_eq!(fs::read(&app.index_path).unwrap(), before);
        for path in [&moved.path, &kept.path] {
            assert_eq!(fs::read(path).unwrap(), PACKAGE_PNG);
            fs::remove_file(path).unwrap();
        }
        finish_tag_test(&app);
    }
}
