// Included as layer_manager::dialog by test_annotation_versions.sh.
// Only the modal controls are scripted. Compare the live layer cache
// against the exact operation stream used by the flattened PNG renderer.
use super::*;
use crate::{flush, invoke, layers::Layers, versions, Case, Document, Point, Shape, Style, ToolbarAction, SIZE};
use lumora_core::annotate::{render::render, RenderOp};
use lumora_core::i18n::{set_language, Language};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

#[derive(Default)]
struct Inputs {
    clicks: VecDeque<(Choice, Vec<usize>)>,
    names: VecDeque<Option<String>>,
    confirms: VecDeque<bool>,
    prompts: Vec<String>,
    names_seen: Vec<String>,
    views: Vec<Vec<(AnnotationId, String, bool, bool)>>,
    notices: Vec<Msg>,
}

thread_local! {
    static INPUT: RefCell<Inputs> = RefCell::new(Inputs::default());
    static MUTATE: Cell<bool> = Cell::new(false);
    static CACHE: RefCell<Layers<Vec<RenderOp>>> = RefCell::new(Layers::new());
}

fn compare_paint(doc: &Document) {
    CACHE.with_borrow_mut(|cache| {
        cache.sync(doc, 2., None, |item, step| render(item, doc.canvas(), step), |_, _| unreachable!());
        assert_eq!(cache.entries().len(), doc.items().len());
        let mut live = Vec::new();
        for (entry, item) in cache.entries().iter().zip(doc.items()) {
            assert_eq!(entry.item, *item);
            assert_eq!(entry.layer.is_empty(), item.layer.hidden);
            if !entry.layer.is_empty() {
                live.push((entry.item.id, entry.layer.clone()));
            }
        }
        let mut exported = Vec::new();
        doc.for_each_rendered(|id, ops| exported.push((id, ops.to_vec())));
        assert_eq!(live, exported);
    });
}

pub(super) fn list(
    state: &State,
    rows: &[Row],
    first: usize,
    total: usize,
    range: &str,
    checked: &mut HashSet<AnnotationId>,
) -> Choice {
    let ed = state.editor.try_borrow_mut().unwrap();
    let doc = ed.document();
    compare_paint(doc);
    assert_eq!(range, trf(Msg::LayersRange, &[&(first + 1), &(first + rows.len()), &total]));
    let view = rows.iter().map(|r| (r.id, r.title(), r.hidden, r.locked)).collect::<Vec<_>>();
    for (row, item) in rows.iter().zip(doc.items().iter().rev().skip(first)) {
        assert_eq!(row.id, item.id);
        assert_eq!(row.hidden, item.layer.hidden);
        assert_eq!(row.locked, item.layer.locked);
    }
    INPUT.with_borrow_mut(|script| {
        script.views.push(view);
        let (choice, marks) = script.clicks.pop_front().expect("unexpected list");
        for i in marks {
            assert!(!rows[i].locked);
            checked.insert(rows[i].id);
        }
        choice
    })
}

pub(super) fn notice(_: &State, message: Msg) {
    INPUT.with_borrow_mut(|script| script.notices.push(message));
}

pub(super) fn confirm(state: &State, prompt: &str) -> bool {
    if MUTATE.replace(false) {
        state.editor.borrow_mut().undo();
    }
    INPUT.with_borrow_mut(|script| {
        script.prompts.push(prompt.into());
        script.confirms.pop_front().expect("unexpected delete")
    })
}

pub(super) fn input(_: &State, draft: &str, help: &str, _: Msg) -> Option<String> {
    INPUT.with_borrow_mut(|script| {
        script.names_seen.push(draft.to_owned());
        script.prompts.push(help.to_owned());
        script.names.pop_front().expect("unexpected rename")
    })
}

fn drawing(n: usize) -> (Case, Vec<AnnotationId>) {
    let case = Case::new();
    let mut doc = Document::new(SIZE);
    let ids =
        (0..n).map(|i| doc.add(Shape::Step { center: Point::new(20. + i as f64, 20.) }, Style::default())).collect();
    case.state.editor.replace(lumora_core::annotate::Editor::with_document(doc));
    CACHE.replace(Layers::new());
    (case, ids)
}

fn run(case: &Case, script: Inputs) -> Inputs {
    INPUT.replace(script);
    invoke(&case.app, &case.state, ToolbarAction::Layers);
    let results = INPUT.take();
    assert!(results.clicks.is_empty() && results.names.is_empty() && results.confirms.is_empty());
    results
}

fn actions(choices: &[Choice]) -> Inputs {
    Inputs { clicks: choices.iter().map(|&choice| (choice, Vec::new())).collect(), ..Default::default() }
}

#[test]
fn localized_toolbar_live_export_save_reopen_restore_and_undo() {
    use Choice::*;
    for lang in Language::ALL {
        set_language(lang);
        let (case, ids) = drawing(3);
        case.save();
        let mut script = actions(&[Rename(0), Visibility(0), Lower(0), Lock(0), Done]);
        script.names = [Some("Ink · 画笔".into())].into();
        let results = run(&case, script);
        assert_eq!(case.state.syncs.get(), 4);
        assert_eq!(results.views[0][0].1, format!("{} #{}", tr(Msg::ToolStep), ids[2]));
        assert!(results.views[2][0].2);
        assert!(results.views[3][1].1.starts_with("Ink · 画笔"));
        assert!(results.views[4][0].3);
        case.save();
        flush(&case.app);
        let saved = crate::lumora_doc::read(&case.path).unwrap();
        assert_eq!(saved.png, crate::ORIGINAL);
        let reopened = saved.to_document().unwrap();
        assert_eq!(reopened.items(), case.state.editor.borrow().document().items());
        assert_eq!(reopened.render_all().iter().map(|(id, _)| *id).collect::<Vec<_>>(), [ids[0], ids[1]]);
        case.state.editor.replace(lumora_core::annotate::Editor::with_document(reopened.clone()));
        CACHE.replace(Layers::new());
        let after = run(&case, actions(&[Done]));
        assert_eq!(after.views[0], results.views[4]);
        case.review(&[Some(1)], vec![versions::Choice::Restore]);
        let labels = &case.state.lists.borrow()[0].0;
        assert!(labels[0].contains(&trf(Msg::LayersVersion, &[&1, &1])));
        assert!(!labels[1].contains(&trf(Msg::LayersVersion, &[&1, &1])));
        let mut ed = case.state.editor.borrow_mut();
        assert_eq!(ed.document().render_all().len(), 3);
        compare_paint(ed.document());
        assert_eq!(ed.undo(), Effect::Redraw);
        assert_eq!(ed.document().items(), reopened.items());
        compare_paint(ed.document());
        assert_eq!(ed.redo(), Effect::Redraw);
        compare_paint(ed.document());
    }
}

#[test]
fn checks_survive_page_moves_and_batch_delete_is_one_undo_step() {
    use Choice::*;
    let (case, ids) = drawing(PAGE + 2);
    let original = case.state.editor.borrow().document().items().to_vec();
    let mut script = actions(&[Next, Raise(0), Previous, Delete, Delete, Done]);
    script.clicks[0].1 = vec![0];
    script.clicks[1].1 = vec![0];
    script.confirms = [false, true].into();
    let result = run(&case, script);
    assert_eq!(result.views[1][0].0, ids[1]);
    assert_eq!(result.views[2][PAGE - 1].0, ids[1]);
    assert_eq!(result.prompts, vec![trf(Msg::LayersConfirm, &[&2]); 2]);
    let mut ed = case.state.editor.borrow_mut();
    assert_eq!(ed.document().items().len(), PAGE);
    assert!(ed.document().get(ids[1]).is_none() && ed.document().get(ids[PAGE + 1]).is_none());
    ed.undo();
    assert_eq!(ed.document().items().len(), PAGE + 2);
    compare_paint(ed.document());
    ed.undo();
    assert_eq!(ed.document().items(), original);
    compare_paint(ed.document());
}

#[test]
fn locked_checks_invalid_name_cancel_and_stale_confirmation_are_safe() {
    use Choice::*;
    let (case, ids) = drawing(2);
    let mut script = actions(&[Lock(0), Delete, Rename(1), Done]);
    script.clicks[0].1 = vec![0];
    let bad = "字".repeat(LayerState::MAX_NAME + 1);
    script.names = [Some(bad.clone()), None].into();
    let result = run(&case, script);
    assert_eq!(result.names_seen, [String::new(), bad]);
    assert!(result.prompts[1].contains(&trf(Msg::LayersInvalid, &[&LayerState::MAX_NAME])));
    assert_eq!(result.notices, [Msg::LayersSelect]);
    assert!(case.state.editor.borrow().document().get(ids[1]).unwrap().layer.locked);
    let mut script = actions(&[Delete]);
    script.clicks[0].1 = vec![1];
    script.confirms = [true].into();
    MUTATE.set(true);
    assert_eq!(run(&case, script).notices, [Msg::LayersBusy]);
    let ed = case.state.editor.borrow();
    assert_eq!(ed.document().items().len(), 2);
    assert!(!ed.document().get(ids[1]).unwrap().layer.locked);
}

#[test]
fn empty_busy_and_closed_editors_do_not_open_the_list() {
    let (case, _) = drawing(0);
    assert_eq!(run(&case, Inputs::default()).notices, [Msg::LayersEmpty]);
    case.state.ai_request.set(1);
    assert_eq!(run(&case, Inputs::default()).notices, [Msg::LayersBusy]);
    case.state.closed.set(true);
    assert!(run(&case, Inputs::default()).notices.is_empty());
}

#[test]
fn arrange_across_pages_snap_and_replay_match_flattened_rendering() {
    use Choice::*;
    for lang in Language::ALL {
        set_language(lang);
        let (case, _) = drawing(10);
        let before = case.state.editor.borrow().document().items().to_vec();
        let mut script = actions(&[
            Arrange(Arrangement::SpaceX),
            Next,
            Arrange(Arrangement::Left),
            ToggleGrid,
            Spacing,
            Arrange(Arrangement::Snap),
            Done,
        ]);
        script.clicks[1].1 = vec![0, 2];
        script.clicks[2].1 = vec![1];
        script.names = [Some("513".into()), Some("12".into())].into();
        let result = run(&case, script);
        assert_eq!(result.notices, [Msg::ArrangeSelection]);
        assert_eq!(result.names_seen, ["8", "513"]);
        assert!(result.prompts[1].contains(tr(Msg::GridInvalid)));
        let mut ed = case.state.editor.borrow_mut();
        assert!(ed.grid().enabled);
        assert_eq!(ed.grid().spacing(), 12);
        assert_eq!(case.state.syncs.get(), 2);
        let mut aligned = before.clone();
        let mut snapped = before.clone();
        for i in [0, 7, 9] {
            aligned[i].shape = Shape::Step { center: Point::new(20., 20.) };
            snapped[i].shape = Shape::Step { center: Point::new(24., 24.) };
        }
        assert_eq!(ed.document().items(), snapped);
        ed.undo();
        assert_eq!(ed.document().items(), aligned);
        compare_paint(ed.document());
        ed.undo();
        assert_eq!(ed.document().items(), before);
        compare_paint(ed.document());
        ed.redo();
        ed.redo();
        assert_eq!(ed.document().items(), snapped);
        compare_paint(ed.document());
    }
}

#[test]
fn arrange_and_grid_labels_match_the_guides_in_each_language() {
    let guide = std::fs::read_to_string("docs/history-keyboard.md").unwrap();
    for (lang, section, file) in [
        (Language::En, "English", Some("README.md")),
        (Language::ZhHans, "简体中文", Some("README.zh-CN.md")),
        (Language::ZhHant, "繁體中文", None),
    ] {
        let section = guide.split_once(&format!("## {section}\n")).unwrap().1.split("\n## ").next().unwrap();
        let readme = file.map(|path| std::fs::read_to_string(path).unwrap());
        for key in [
            Msg::LayersTitle,
            Msg::ArrangeLeft,
            Msg::ArrangeCenterX,
            Msg::ArrangeRight,
            Msg::ArrangeTop,
            Msg::ArrangeCenterY,
            Msg::ArrangeBottom,
            Msg::ArrangeSpaceX,
            Msg::ArrangeSpaceY,
            Msg::ArrangeSnap,
            Msg::GridOff,
            Msg::GridOn,
            Msg::GridSpacing,
            Msg::LayersDone,
        ] {
            let label = format!("**{}**", key.text(lang));
            assert!(section.contains(&label), "{lang:?} {key:?} {label}");
            if let Some(doc) = &readme {
                assert!(doc.contains(&label), "{lang:?} {key:?} {label}");
            }
        }
    }
}
