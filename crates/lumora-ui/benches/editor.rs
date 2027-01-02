//! cargo bench --locked -j 1 -p lumora-ui --bench editor
//! Append `-- --undo-redo` to time history traversal alone.
//! Pass `-- --undo-splice` for single-stroke insertion and deletion replay.
//! Pass `-- --undo-stroke-edits --short` for strokes replayed with adjacent edits.
//! Pass `-- --undo-stroke-splices --short` for strokes mixed with edits to other layers.
//! Pass `-- --undo-stroke-pairs --short` for consecutive pen and highlighter edits.
//! Pass `-- --undo-stroke-triples --short` to vary the position of a long stroke among three edits.
//! Pass `-- --undo-series` for runs of 64 individual insertions or deletions.
//! Pass `-- --undo-interleaved --short` for splices alternating with other edits.
//! Pass `-- --undo-batches` for consecutive groups, mixed additions and clears.
//! Pass `-- --undo-batch-selection` for batch replay with different layers selected.
//! Pass `-- --undo-selection` to replay edits with a different layer selected.
//! Add `--short` for one warm-up and nine measured samples.
//! Times the shared Rust work separately from the macOS bitmap compositor.
//! Pass `-- --layers` for a short paired live layer comparison.
//! Pass `-- --layer-order` for a short paired reorder / undo / redo comparison.
//! Pass `-- --layer-splice` for paired insertions, removals and badge renumbering.
//! Pass `-- --layer-text` for inline text confirmation, replacement and deletion.
//! Pass `-- --layer-finish` for gesture release and crop history with a warm cache.
//! Pass `-- --layer-stroke` for the original owned stroke display lists.
//! Pass `-- --layer-stroke-live` to borrow the ops as the native layer builder does.
//! Pass `-- --layer-stroke-snap --short` for highlighter drags with Shift held.
//! Pass `-- --layer-stroke-growth --short` for continuous drags across buffer growth.
//! Pass `-- --layer-tail` for smart redaction batches and their undo / redo.
//! Pass `-- --layer-replay` for empty canvases and the redaction reuse limit.
//! Pass `-- --layer-reconcile --short` for cache sync after two edits between frames.
//! Pass `-- --layer-structural --short` for paired splices, moves and badge renumbering.
//! Pass `-- --layer-badge-style --short` for a badge splice paired with a style change.

// Cargo sets cfg(test) for harness-free benches but omits #[test] functions.
// Native-only fields are passed to black_box with the whole update so the
// same benchmark can run against older layer implementations.
#[allow(unused_imports, dead_code)]
#[path = "../src/editor/layers.rs"]
mod layers;

use std::cell::Cell;
use std::hint::black_box;
use std::time::Instant;

use layers::{LayerUpdate, Layers};
use lumora_core::annotate::{
    Annotation, Command, Document, Editor, Effect, Fill, Input, Key, RedactMode, RenderOp, Shape, Style, Tool,
};
use lumora_core::{Point, Rect, Size};

fn iterations() -> (usize, usize) {
    if std::env::args().any(|s| s == "--short") {
        (1, 9)
    } else if std::env::args().any(|s| s == "--bench") {
        (3, 41)
    } else {
        (0, 1)
    }
}

fn measure<T>(name: &str, mut run: impl FnMut() -> T, check: impl Fn(T)) {
    let (warmup, samples) = iterations();
    let mut times = Vec::with_capacity(samples);
    for i in 0..warmup + samples {
        let start = Instant::now();
        let output = black_box(run());
        let elapsed = start.elapsed();
        check(output);
        if i >= warmup {
            times.push(elapsed.as_secs_f64() * 1_000.0);
        }
    }
    report(name, times);
}

fn report(name: &str, mut times: Vec<f64>) {
    let samples = times.len();
    times.sort_by(f64::total_cmp);
    let p95 = times[(samples * 95).div_ceil(100) - 1];
    println!("{name}\t{samples}\t{:.6}\t{p95:.6}", times[samples / 2]);
}

fn fixture(count: usize) -> Document {
    let mut items = Vec::with_capacity(count);
    for i in 0..count {
        let x = 16.0 + (i * 71 % 880) as f64;
        let y = 16.0 + (i * 47 % 470) as f64;
        let center = Point::new(x, y);
        let rect = Rect::new(x, y, 48.0, 24.0);
        let points = || (0..32).map(|j| Point::new(x + f64::from(j), y + f64::from(j % 5))).collect();
        let shape = match i % 12 {
            0 | 4 | 8 => Shape::Step { center },
            1 => Shape::Rect { rect, rounded: true },
            2 => Shape::Ellipse { rect },
            3 => Shape::Pen { points: points() },
            5 => Shape::Highlighter { points: points() },
            6 => Shape::Arrow { start: center, end: rect.mid(), control: None },
            7 => Shape::Line { start: center, end: rect.mid() },
            9 => Shape::Text { origin: center, text: format!("Lumora {i}"), size: rect.size, background: true },
            10 => Shape::Redact { rect, mode: RedactMode::Pixelate },
            _ => Shape::Redact { rect, mode: RedactMode::Blur },
        };
        let style = Style { fill: Fill::Translucent, opacity: 75, ..Style::default() };
        items.push(Annotation { layer: Default::default(), id: i as u64 * 3 + 1, shape, style });
    }
    // Non-contiguous creation ids, with the newest half sent behind the oldest.
    items.rotate_left(count / 2);
    Document::from_parts(Size::new(960.0, 540.0), items, Some(Rect::new(80.0, 40.0, 640.0, 360.0))).unwrap()
}

fn editor(count: usize) {
    let doc = fixture(count);
    let steps: Vec<_> = doc.items().iter().map(|a| (a.id, doc.step_number(a.id))).collect();
    let expected: Vec<_> = doc.items().iter().map(|a| (a.id, doc.render_item(a.id))).collect();
    measure(
        &format!("layer_steps_{count}"),
        || black_box(&doc).items_with_steps().map(|(a, n)| (a.id, n)).collect::<Vec<_>>(),
        |actual| assert_eq!(actual, steps),
    );
    measure(&format!("render_all_{count}"), || black_box(&doc).render_all(), |actual| assert_eq!(actual, expected));
    // Compare every op once outside timing. During timing consume each slice
    // synchronously like flatten(), without retaining the display list.
    let mut reference = expected.iter();
    doc.for_each_rendered(|id, ops| {
        let (want_id, want_ops) = reference.next().unwrap();
        assert_eq!(id, *want_id);
        assert_eq!(ops, want_ops);
    });
    assert!(reference.next().is_none());
    let op_count = expected.iter().map(|(_, ops)| ops.len()).sum::<usize>();
    measure(
        &format!("export_ops_{count}"),
        || {
            let mut total = 0;
            black_box(&doc).for_each_rendered(|id, ops| total += black_box((id, ops)).1.len());
            total
        },
        |n| assert_eq!(n, op_count),
    );
}

// Both live benchmarks build the real display list without native objects.
fn sync_layers(cache: &mut Layers<Vec<RenderOp>>, doc: &Document, incremental: bool) -> LayerUpdate<Vec<RenderOp>> {
    let canvas = doc.canvas();
    let build = |item: &Annotation, step| lumora_core::annotate::render::render(item, canvas, step);
    if incremental {
        cache.sync(black_box(doc), 2.0, None, build, |_, _| unreachable!())
    } else {
        cache.sync_all(black_box(doc), 2.0, None, build, |_, _| unreachable!())
    }
}

fn check_frame(cache: &Layers<Vec<RenderOp>>, doc: &Document) {
    assert_eq!(cache.entries().len(), doc.items().len());
    for (c, (id, ops)) in cache.entries().iter().zip(doc.render_all()) {
        assert_eq!(c.item.id, id);
        assert_eq!(c.layer, ops);
    }
}

// Miss two revisions between frames. Time only cache reconciliation and
// preparing the parent's child list. Each sample covers eight edits and
// eight returns to the original frame, with the same warm cache.
fn reconcile_layers(count: usize, cases: &[&str]) {
    let (warmup, samples) = iterations();
    let mut doc = fixture(count);
    let mut cache = Layers::new();
    sync_layers(&mut cache, &doc, true);
    let mid = count / 2 + 1; // A rectangle in the rotated fixture.
    let id = doc.items()[mid].id;
    let next = doc.items()[mid + 1].id;
    let other = doc.items()[count / 4].id;
    let older = doc.items()[3 * count / 4].id;
    let left = count / 4 + 1;
    let earlier = doc.items()[left].id;
    let added = count as u64 * 3 + 1;
    let template = doc.items()[mid].clone();
    let insert = |doc: &mut Document, index, id| {
        doc.execute(lumora_core::annotate::Command::Insert { index, item: Annotation { id, ..template.clone() } })
    };
    // The two badges straddle the rotation. Use gaps in their creation
    // IDs to exercise renumbering independently of the paint indices.
    let badge = doc.items()[count / 4].clone();
    let insert_badge = |doc: &mut Document, index, id| {
        doc.execute(lumora_core::annotate::Command::Insert { index, item: Annotation { id, ..badge.clone() } })
    };
    let restyle = |doc: &mut Document, id| doc.update(id, |a| a.style.opacity = 45);
    for &case in cases {
        let mut times = Vec::with_capacity(samples);
        for sample in 0..warmup + samples {
            let mut elapsed = std::time::Duration::ZERO;
            for frame in 0..16 {
                if frame % 2 == 0 {
                    assert!(match case {
                        "back" => restyle(&mut doc, other) && doc.send_to_back(id),
                        "front" => restyle(&mut doc, other) && doc.bring_to_front(id),
                        "block" => doc.send_to_back(next) && doc.send_to_back(id),
                        "splice" => restyle(&mut doc, other) && doc.remove(id),
                        "mixed" => doc.send_to_back(id) && doc.bring_to_front(other),
                        "style" => restyle(&mut doc, other) && restyle(&mut doc, id),
                        "remove_two" => doc.remove(id) && doc.remove(earlier),
                        "insert_two" => insert(&mut doc, left, added) && insert(&mut doc, mid, added + 1),
                        "remove_insert" => doc.remove(id) && insert(&mut doc, left, added),
                        "insert_remove" => insert(&mut doc, mid, added) && doc.remove(earlier),
                        "insert_move" => insert(&mut doc, mid, added) && doc.send_to_back(added),
                        "move_remove" => doc.send_to_back(id) && doc.remove(earlier),
                        "remove_move" => doc.remove(id) && doc.bring_to_front(earlier),
                        "move_insert" => doc.bring_to_front(earlier) && insert(&mut doc, mid, added),
                        "badge_remove" => doc.remove(other) && doc.remove(id),
                        "badge_remove_two" => doc.remove(older) && doc.remove(other),
                        "badge_insert_two" => {
                            insert_badge(&mut doc, mid, older + 1) && insert_badge(&mut doc, left, other + 1)
                        }
                        "badge_remove_insert" => doc.remove(other) && insert_badge(&mut doc, mid, older + 1),
                        "badge_insert_remove" => insert_badge(&mut doc, left, added) && doc.remove(id),
                        "badge_insert_move" => insert_badge(&mut doc, left, other + 1) && doc.send_to_back(older),
                        "badge_move_remove" => doc.send_to_back(id) && doc.remove(other),
                        "badge_remove_move" => doc.remove(older) && doc.bring_to_front(other),
                        "badge_move_insert" => doc.bring_to_front(earlier) && insert_badge(&mut doc, mid, older + 1),
                        "style_remove" => restyle(&mut doc, id) && doc.remove(other),
                        "remove_style" => doc.remove(older) && restyle(&mut doc, id),
                        "style_insert" => restyle(&mut doc, id) && insert_badge(&mut doc, left, other + 1),
                        "insert_style" => insert_badge(&mut doc, mid, added) && restyle(&mut doc, earlier),
                        "style_renumber" => restyle(&mut doc, other) && doc.remove(older),
                        "renumber_style" => insert_badge(&mut doc, mid, older + 1) && restyle(&mut doc, other),
                        "style_removed" => restyle(&mut doc, other) && doc.remove(other),
                        "style_added" => insert_badge(&mut doc, left, added) && restyle(&mut doc, added),
                        _ => unreachable!(),
                    });
                } else {
                    assert!(doc.undo() && doc.undo());
                }
                let start = Instant::now();
                let update = sync_layers(&mut cache, &doc, true);
                assert!(matches!(update, LayerUpdate::Reload));
                black_box(cache.entries().iter().map(|c| &c.layer).collect::<Vec<_>>());
                elapsed += start.elapsed();
                if sample == 0 || frame == 15 {
                    check_frame(&cache, &doc);
                }
            }
            if sample >= warmup {
                times.push(elapsed.as_secs_f64() * 1_000.0);
            }
        }
        report(&format!("reconcile_{case}_{count}"), times);
    }
}

// During drags, time only reconciliation and preparing the parent update.
fn layer_pass(count: usize, incremental: bool, check_each: bool) -> f64 {
    let mut doc = fixture(count);
    let mut cache = Layers::new();
    sync_layers(&mut cache, &doc, false);
    let mut elapsed = std::time::Duration::ZERO;
    const EDITS: usize = 32;
    for tick in 0..EDITS {
        let index = tick * 37 % count;
        let mut item = doc.items()[index].clone();
        item.shape = item.shape.translated(1.0, 2.0);
        doc.set_untracked(item);
        let start = Instant::now();
        let update = sync_layers(&mut cache, &doc, incremental);
        let replaced = match update {
            LayerUpdate::Reload => {
                black_box(cache.entries().iter().map(|c| &c.layer).collect::<Vec<_>>());
                None
            }
            LayerUpdate::Replace { index, old } => {
                black_box((&old, &cache.entries()[index].layer));
                Some(index)
            }
            _ => panic!("missed edit"),
        };
        elapsed += start.elapsed();
        assert_eq!(replaced, incremental.then_some(index));
        assert_eq!(cache.entries().len(), count);
        assert_eq!(cache.entries()[index].item, doc.items()[index]);
        // Verify every intermediate frame in the warmup and correctness run.
        // Avoid allocating a complete display list between timed edits.
        if check_each || tick + 1 == EDITS {
            check_frame(&cache, &doc);
        }
    }
    elapsed.as_secs_f64() * 1_000.0
}

// Include the same document command and history work on both paths. The
// only difference is full reconciliation vs. moving the existing child.
fn order_pass(count: usize, incremental: bool, check_each: bool) -> f64 {
    let mut doc = fixture(count);
    let mut cache = Layers::new();
    sync_layers(&mut cache, &doc, false);
    let mut elapsed = std::time::Duration::ZERO;
    const GROUPS: usize = 8;
    for group in 0..GROUPS {
        let middle = (group * 2 + 1) * count / (2 * GROUPS);
        let id = doc.items()[middle].id;
        let (first, last) = if group % 2 == 0 { (0, count - 1) } else { (count - 1, 0) };
        for (action, target) in [first, middle, first, last].into_iter().enumerate() {
            let start = Instant::now();
            let changed = match action {
                1 => doc.undo(),
                2 => doc.redo(),
                _ if target == 0 => doc.send_to_back(id),
                _ => doc.bring_to_front(id),
            };
            let update = sync_layers(&mut cache, &doc, incremental);
            let moved = match update {
                LayerUpdate::Reload => {
                    black_box(cache.entries().iter().map(|c| &c.layer).collect::<Vec<_>>());
                    None
                }
                LayerUpdate::Move { index } => {
                    black_box((index, &cache.entries()[index as usize].layer));
                    Some(index as usize)
                }
                _ => panic!("missed reorder"),
            };
            elapsed += start.elapsed();
            assert!(changed);
            assert_eq!(moved, incremental.then_some(target));
            assert_eq!(doc.items()[target].id, id);
            assert_eq!(cache.entries().len(), count);
            assert_eq!(cache.entries()[target].item, doc.items()[target]);
            if check_each || (group + 1 == GROUPS && action == 3) {
                check_frame(&cache, &doc);
            }
        }
    }
    elapsed.as_secs_f64() * 1_000.0
}

#[derive(Clone, Copy)]
enum Splice {
    Append,
    Badge,
    Delete,
    Renumber,
}

// Each group returns to the original document via undo, redo, undo.
// Both paths pay for the same commands, rendering and history traversal.
fn splice_pass(count: usize, edit: Splice, incremental: bool, check_each: bool) -> f64 {
    let mut doc = fixture(count);
    let original = doc.items().to_vec();
    let mut cache = Layers::new();
    sync_layers(&mut cache, &doc, false);
    let mut elapsed = std::time::Duration::ZERO;
    const GROUPS: usize = 8;
    for group in 0..GROUPS {
        let deleting = matches!(edit, Splice::Delete | Splice::Renumber);
        let index = match edit {
            // Odd positions in both rotated fixtures are never badges.
            Splice::Delete => ((group * 2 + 1) * count / (2 * GROUPS)) | 1,
            Splice::Renumber => {
                // Sample creation ranks below the newest, then undo the fixture's rotation.
                let rank = group * (count / 4 - 1) / GROUPS;
                let index = (4 * rank + count / 2) % count;
                assert_eq!(doc.step_number(original[index].id), Some(rank as u32 + 1));
                index
            }
            _ => count,
        };
        for action in 0..4 {
            let start = Instant::now();
            let changed = match action {
                0 if deleting => doc.remove(original[index].id),
                0 => {
                    let shape = match edit {
                        Splice::Append => Shape::Rect { rect: Rect::new(8.0, 9.0, 48.0, 24.0), rounded: true },
                        Splice::Badge => Shape::Step { center: Point::new(32.0, 21.0) },
                        Splice::Delete | Splice::Renumber => unreachable!(),
                    };
                    doc.add(shape, Style::default());
                    true
                }
                2 => doc.redo(),
                _ => doc.undo(),
            };
            let (inserted, removed) = match sync_layers(&mut cache, &doc, incremental) {
                LayerUpdate::Reload => {
                    black_box(cache.entries().iter().map(|c| &c.layer).collect::<Vec<_>>());
                    (None, false)
                }
                LayerUpdate::Insert { index } => {
                    black_box((index, &cache.entries()[index as usize].layer));
                    (Some(index as usize), false)
                }
                LayerUpdate::Remove { old } => {
                    black_box(&old);
                    (None, true)
                }
                _ => panic!("missed insertion or removal"),
            };
            elapsed += start.elapsed();
            let adding = (action % 2 == 0) != deleting;
            assert!(changed);
            // Renumbering replaces multiple children, so both paths prepare the parent array.
            let single = incremental && !matches!(edit, Splice::Renumber);
            assert_eq!(inserted, (single && adding).then_some(index));
            assert_eq!(removed, single && !adding);
            assert_eq!(cache.entries().len(), doc.items().len());
            if check_each || (group + 1 == GROUPS && action == 3) {
                check_frame(&cache, &doc);
            }
        }
        assert_eq!(doc.items(), original);
    }
    elapsed.as_secs_f64() * 1_000.0
}

#[derive(Clone, Copy)]
enum TextEdit {
    Confirm,
    Replace,
    Clear,
}

// Open an existing field, then commit through the editor. Restore the
// original document outside the timed interval before moving to another id.
fn text_pass(count: usize, edit: TextEdit, incremental: bool, check_each: bool) -> f64 {
    let mut editor = Editor::with_document(fixture(count));
    let doc = editor.document();
    let targets: Vec<_> = doc
        .items()
        .iter()
        .filter_map(|item| match &item.shape {
            Shape::Text { text, size, .. } => Some((item.id, text.clone(), *size)),
            _ => None,
        })
        .collect();
    let canvas = doc.canvas();
    let build = |item: &Annotation, step| (lumora_core::annotate::render::render(item, canvas, step), Cell::new(false));
    let hide = |layer: &(Vec<RenderOp>, Cell<bool>), hidden| layer.1.set(hidden);
    let mut cache = Layers::new();
    cache.sync_all(doc, 2.0, None, build, hide);
    let mut elapsed = std::time::Duration::ZERO;
    const FIELDS: usize = 16;
    for i in 0..FIELDS {
        let (id, original, size) = &targets[i * 37 % targets.len()];
        let text = match edit {
            TextEdit::Confirm => original.as_str(),
            TextEdit::Replace => "Edited text",
            TextEdit::Clear => "",
        };
        for editing in [Some(*id), None] {
            let start = Instant::now();
            if editing.is_none() {
                black_box(editor.commit_text(Some(*id), Point::ZERO, text, *size));
            }
            let doc = black_box(editor.document());
            let update = if incremental {
                cache.sync(doc, 2.0, editing, build, hide)
            } else {
                cache.sync_all(doc, 2.0, editing, build, hide)
            };
            let changed = match update {
                LayerUpdate::Unchanged => false,
                LayerUpdate::Reload => {
                    black_box(cache.entries().iter().map(|c| &c.layer).collect::<Vec<_>>());
                    true
                }
                LayerUpdate::Replace { index, old } => {
                    black_box((&old, &cache.entries()[index].layer));
                    true
                }
                LayerUpdate::Remove { old } => {
                    black_box(&old);
                    true
                }
                _ => panic!("unexpected text update"),
            };
            elapsed += start.elapsed();
            assert_eq!(changed, editing.is_none() && !matches!(edit, TextEdit::Confirm));
            if check_each || i + 1 == FIELDS {
                assert_eq!(cache.entries().len(), doc.items().len());
                for (c, (id, ops)) in cache.entries().iter().zip(doc.render_all()) {
                    assert_eq!(c.item.id, id);
                    assert_eq!(c.layer.0, ops);
                    assert_eq!(c.layer.1.get(), editing == Some(id));
                }
            }
        }
        if !matches!(edit, TextEdit::Confirm) {
            assert_eq!(editor.undo(), Effect::Redraw);
            cache.sync(editor.document(), 2.0, None, build, hide);
        }
    }
    elapsed.as_secs_f64() * 1_000.0
}

#[derive(Clone, Copy, PartialEq)]
enum Finish {
    Release,
    Adjust,
    Crop,
}

// Start each release from a displayed drag. Include the actual editor
// command, reconciliation and parent update preparation on both paths.
fn finish_pass(count: usize, edit: Finish, incremental: bool, check_each: bool) -> f64 {
    let drawing = edit != Finish::Crop;
    let mut editor = Editor::with_document(fixture(count - usize::from(drawing)));
    let crop = editor.document().crop();
    let mut cache = Layers::new();
    sync_layers(&mut cache, editor.document(), false);
    let mut elapsed = std::time::Duration::ZERO;
    const EDITS: usize = 32;
    for tick in 0..EDITS {
        let at = Point::new(190.0 + tick as f64, 160.0);
        if drawing {
            editor.set_tool(Tool::Rect);
            editor.handle(Input::Down { at: Point::new(100.0, 80.0), clicks: 1, shift: false });
            editor.handle(Input::Drag { at, shift: false });
            sync_layers(&mut cache, editor.document(), true);
        }
        let up = if edit == Finish::Adjust { Point::new(at.x + 5.0, at.y) } else { at };
        let revision = editor.document().revision();
        let start = Instant::now();
        let effect = if drawing {
            editor.handle(Input::Up { at: up, shift: false })
        } else {
            match tick % 4 {
                0 => editor.reset_crop(),
                2 => editor.redo(),
                _ => editor.undo(),
            }
        };
        let update = sync_layers(&mut cache, editor.document(), incremental);
        let changed = match update {
            LayerUpdate::Reload => {
                black_box(cache.entries().iter().map(|c| &c.layer).collect::<Vec<_>>());
                true
            }
            LayerUpdate::Replace { index, old } => {
                black_box((&old, &cache.entries()[index].layer));
                true
            }
            LayerUpdate::Unchanged => false,
            _ => panic!("unexpected layer update on release or crop"),
        };
        elapsed += start.elapsed();

        let doc = editor.document();
        assert_eq!(doc.items().len(), count);
        assert_eq!(doc.revision(), revision + if edit == Finish::Adjust { 2 } else { 1 });
        if drawing {
            let item = &doc.items()[count - 1];
            assert_eq!(effect, Effect::Inserted(item.id));
            assert_eq!(&cache.entries()[count - 1].item, item);
        } else {
            assert_eq!(effect, Effect::Redraw);
            assert_eq!(doc.crop(), if tick % 2 == 0 { None } else { crop });
        }
        assert_eq!(changed, edit == Finish::Adjust);
        if check_each || tick + 1 == EDITS {
            check_frame(&cache, doc);
        }
        if drawing {
            assert_eq!(editor.undo(), Effect::Redraw);
            sync_layers(&mut cache, editor.document(), true);
        }
    }
    elapsed.as_secs_f64() * 1_000.0
}

fn live_layers(count: usize, pass: impl Fn(usize, bool, bool) -> f64, names: [&str; 2]) {
    let (warmup, samples) = if std::env::args().any(|s| s == "--bench") { (1, 9) } else { (0, 1) };
    let mut full = Vec::new();
    let mut single = Vec::new();
    for i in 0..warmup + samples {
        let first = i % 2 == 0;
        for incremental in [first, !first] {
            let ms = pass(count, incremental, i == 0);
            if i >= warmup {
                if incremental { &mut single } else { &mut full }.push(ms);
            }
        }
    }
    report(&format!("{}_{count}", names[0]), full);
    report(&format!("{}_{count}", names[1]), single);
}

// Time the first application separately (both vectors may grow). Then
// measure 16 undo/redo pairs with the same document and warm layer cache.
fn tail_layers(count: usize, batch: usize) {
    let samples = if std::env::args().any(|s| s == "--bench") { 5 } else { 1 };
    let rects: Vec<_> = (0..batch).map(|i| Rect::new(40.0, 24.0 + 12.0 * i as f64, 64.0, 10.0)).collect();
    let mut apply = Vec::new();
    let mut undo = Vec::new();
    let mut redo = Vec::new();
    for run in 0..=samples {
        let mut editor = Editor::with_document(fixture(count));
        let mut cache = Layers::new();
        sync_layers(&mut cache, editor.document(), false);
        let sync = |cache: &mut Layers<Vec<RenderOp>>, doc: &Document| {
            let update = sync_layers(cache, doc, true);
            match update {
                LayerUpdate::Reload => {
                    black_box(cache.entries().iter().map(|c| &c.layer).collect::<Vec<_>>());
                }
                LayerUpdate::Unchanged => panic!("missed batch"),
                _ => {
                    // A detached child may be retained by the cache or the update.
                    black_box((&*cache, &cache.entries()[count..], &update));
                }
            }
        };
        let start = Instant::now();
        let result = editor.add_redactions(black_box(&rects), RedactMode::Pixelate);
        sync(&mut cache, editor.document());
        let first = start.elapsed();
        assert_eq!(result, (batch, Effect::Redraw));
        if run == 0 {
            check_frame(&cache, editor.document());
        }
        let mut removed = std::time::Duration::ZERO;
        let mut restored = std::time::Duration::ZERO;
        for _ in 0..16 {
            let start = Instant::now();
            let effect = editor.undo();
            sync(&mut cache, editor.document());
            removed += start.elapsed();
            assert_eq!(effect, Effect::Redraw);
            assert_eq!(editor.document().items().len(), count);
            if run == 0 {
                check_frame(&cache, editor.document());
            }
            let start = Instant::now();
            let effect = editor.redo();
            sync(&mut cache, editor.document());
            restored += start.elapsed();
            assert_eq!(effect, Effect::Redraw);
            assert_eq!(editor.document().items().len(), count + batch);
            if run == 0 {
                check_frame(&cache, editor.document());
            }
        }
        check_frame(&cache, editor.document());
        if run > 0 {
            apply.push(first.as_secs_f64() * 1_000.0);
            undo.push(removed.as_secs_f64() * 1_000.0);
            redo.push(restored.as_secs_f64() * 1_000.0);
        }
    }
    for (name, times) in [("apply", apply), ("undo", undo), ("redo", redo)] {
        report(&format!("tail_{name}_{count}_{batch}"), times);
    }
}

fn stroke_sample(i: usize) -> Point {
    Point::new(32.0 + 2.0 * (i % 768).abs_diff(384) as f64, 64.0 + (i % 5) as f64)
}

// Borrow the preview as the native builder does. Only retain full
// display lists when validating the frame outside the timed runs.
fn sync_live_stroke(cache: &mut Layers<Vec<RenderOp>>, editor: &Editor, validate: bool) -> LayerUpdate<Vec<RenderOp>> {
    let doc = black_box(editor.document());
    let build = |item: &Annotation, step| {
        let consume = |ops: &[RenderOp]| {
            black_box(ops);
            if validate {
                ops.to_vec()
            } else {
                Vec::new()
            }
        };
        match editor.live_stroke(item.id) {
            Some(ops) => consume(ops),
            None => consume(&lumora_core::annotate::render::render(item, doc.canvas(), step)),
        }
    };
    cache.sync(doc, 2.0, None, build, |_, _| unreachable!())
}

// Time 32 pointer events on a displayed stroke. The suffix is the number
// of points already drawn, independent of the 31 background layers.
fn stroke_layers(tool: Tool, name: &str, points: usize, live: bool) {
    const EVENTS: usize = 32;
    let samples = if std::env::args().any(|s| s == "--bench") { 9 } else { 1 };
    let mut jitter = Vec::new();
    let mut draw = Vec::new();
    for run in 0..=samples {
        let mut editor = Editor::with_document(fixture(31));
        editor.set_tool(tool);
        editor.handle(Input::Down { at: stroke_sample(0), clicks: 1, shift: false });
        for i in 1..points {
            editor.handle(Input::Drag { at: stroke_sample(i), shift: false });
        }
        let mut cache = Layers::new();
        let sync = |cache: &mut Layers<Vec<RenderOp>>, editor: &Editor, incremental| {
            if live {
                sync_live_stroke(cache, editor, run == 0)
            } else {
                sync_layers(cache, editor.document(), incremental)
            }
        };
        sync(&mut cache, &editor, false);
        let last = stroke_sample(points - 1);
        for (accepted, times) in [(false, &mut jitter), (true, &mut draw)] {
            let revision = editor.document().revision();
            let start = Instant::now();
            for i in 0..EVENTS {
                let at = if accepted { stroke_sample(points + i) } else { Point::new(last.x + 0.25, last.y) };
                let effect = editor.handle(black_box(Input::Drag { at, shift: false }));
                let update = sync(&mut cache, &editor, true);
                black_box((&effect, &update));
                if run == 0 {
                    assert_eq!(effect, Effect::Redraw);
                    if accepted {
                        assert!(matches!(update, LayerUpdate::Replace { index: 31, .. }));
                    } else {
                        assert!(matches!(update, LayerUpdate::Unchanged));
                    }
                    check_frame(&cache, editor.document());
                }
            }
            let elapsed = start.elapsed();
            assert_eq!(editor.document().revision() - revision, if accepted { EVENTS as u64 } else { 0 });
            if live && run > 0 {
                let item = &editor.document().items()[31];
                assert_eq!(cache.entries()[31].item, *item);
                if let Some(ops) = editor.live_stroke(item.id) {
                    assert_eq!(ops, lumora_core::annotate::render::render(item, editor.document().canvas(), None));
                }
            } else {
                check_frame(&cache, editor.document());
            }
            if run > 0 {
                times.push(elapsed.as_secs_f64() * 1_000.0);
            }
        }
    }
    report(&format!("{name}_draw_{points}"), draw);
    report(&format!("{name}_jitter_{points}"), jitter);
}

// Start with an existing two-point line. Both directions are slightly
// off-axis so each changed endpoint goes through angle snapping.
fn stroke_snap(name: &str, rise: f64) {
    const EVENTS: usize = 32;
    let (warmup, samples) = iterations();
    let mut times = Vec::with_capacity(samples);
    let anchor = stroke_sample(0);
    let drag = |i: usize| {
        let distance = 10.0 + 3.0 * i as f64;
        Input::Drag { at: Point::new(anchor.x - distance, anchor.y + rise * distance + 1.0), shift: true }
    };
    for run in 0..warmup + samples {
        let mut editor = Editor::with_document(fixture(31));
        editor.set_tool(Tool::Highlighter);
        editor.handle(Input::Down { at: anchor, clicks: 1, shift: true });
        editor.handle(drag(0));
        let mut cache = Layers::new();
        sync_live_stroke(&mut cache, &editor, run < warmup);
        let revision = editor.document().revision();
        let start = Instant::now();
        for i in 1..=EVENTS {
            let effect = editor.handle(black_box(drag(i)));
            let update = sync_live_stroke(&mut cache, &editor, run < warmup);
            black_box((&effect, &update));
            if run < warmup {
                assert_eq!(effect, Effect::Redraw);
                assert!(matches!(update, LayerUpdate::Replace { index: 31, .. }));
                check_frame(&cache, editor.document());
            }
        }
        let elapsed = start.elapsed();
        let doc = editor.document();
        let item = &doc.items()[31];
        assert_eq!(doc.revision() - revision, EVENTS as u64);
        assert_eq!(cache.entries()[31].item, *item);
        assert!(matches!(&item.shape, Shape::Highlighter { points } if points.len() == 2));
        let expected = lumora_core::annotate::render::render(item, doc.canvas(), None);
        assert_eq!(editor.live_stroke(item.id), Some(expected.as_slice()));
        if run >= warmup {
            times.push(elapsed.as_secs_f64() * 1_000.0);
        }
    }
    report(name, times);
}

// Keep the same cache from pointer down. Measure both sides of the
// 2,048-point boundary so a shifted allocation cannot disappear from
// the comparison. Each window is named for its starting point count.
fn stroke_growth(tool: Tool, name: &str) {
    const BATCH: usize = 32;
    const ENDS: [usize; 3] = [1920, 2560, 3072];
    // Track cache growth separately from the document and curve.
    const WINDOWS: [usize; 5] = [768, 1024, 1536, 2048, 2304];
    const BATCHES: usize = ENDS[ENDS.len() - 1] / BATCH;
    let (warmup, samples) = iterations();
    let mut totals = ENDS.map(|_| Vec::with_capacity(samples));
    let mut peaks = ENDS.map(|_| Vec::with_capacity(samples));
    let mut windows = WINDOWS.map(|_| Vec::with_capacity(samples));
    for run in 0..warmup + samples {
        let mut editor = Editor::with_document(fixture(31));
        editor.set_tool(tool);
        editor.handle(Input::Down { at: stroke_sample(0), clicks: 1, shift: false });
        let revision = editor.document().revision();
        let mut cache = Layers::new();
        sync_live_stroke(&mut cache, &editor, false);
        let mut batches = [0.0; BATCHES];
        for (batch, duration) in batches.iter_mut().enumerate() {
            let first = batch * BATCH;
            let start = Instant::now();
            // The first sample was the press. The first batch has 31 drags.
            for i in first.max(1)..first + BATCH {
                let effect = editor.handle(black_box(Input::Drag { at: stroke_sample(i), shift: false }));
                let update = sync_live_stroke(&mut cache, &editor, false);
                black_box((&effect, &update));
            }
            *duration = start.elapsed().as_secs_f64() * 1_000.0;
            if run < warmup || batch + 1 == BATCHES {
                let doc = editor.document();
                let item = &doc.items()[31];
                assert_eq!(doc.revision() - revision, (first + BATCH - 1) as u64);
                assert_eq!(cache.entries()[31].item, *item);
                let expected = lumora_core::annotate::render::render(item, doc.canvas(), None);
                assert_eq!(editor.live_stroke(item.id), Some(expected.as_slice()));
            }
        }
        if run >= warmup {
            for (i, end) in ENDS.into_iter().enumerate() {
                let times = &batches[..end / BATCH];
                totals[i].push(times.iter().sum());
                peaks[i].push(times.iter().copied().fold(0.0, f64::max));
            }
            for (i, start) in WINDOWS.into_iter().enumerate() {
                windows[i].push(batches[start / BATCH]);
            }
        }
    }
    for (end, (total, peak)) in ENDS.into_iter().zip(totals.into_iter().zip(peaks)) {
        report(&format!("{name}_total_{end}"), total);
        report(&format!("{name}_peak_{end}"), peak);
    }
    for (start, times) in WINDOWS.into_iter().zip(windows) {
        report(&format!("{name}_window_{start}"), times);
    }
}

// Traverse the same history in both directions. Keep fixture construction,
// state comparisons and view rendering out of the two timed intervals.
fn history(name: &str, mut editor: Editor, before: &[Annotation], steps: usize) {
    // Each edit bumps the revision once, plus one per item in a batch.
    let delta = (steps + before.len().abs_diff(editor.document().items().len())) as u64;
    replay_history(name, std::slice::from_mut(&mut editor), before, steps, delta);
}

fn replay_history(name: &str, editors: &mut [Editor], before: &[Annotation], steps: usize, delta: u64) {
    let editor = &editors[0];
    let after = editor.document().items().to_vec();
    let crop = editor.document().crop();
    let selected = editor.selected();
    let (warmup, samples) = iterations();
    let mut undo = Vec::with_capacity(samples);
    let mut redo = Vec::with_capacity(samples);
    assert_eq!(editor.document().history().undo_len(), steps);
    assert_eq!(editor.document().revision(), delta);
    for i in 0..warmup + samples {
        for (action, expected, depth, times) in [
            (Editor::undo as fn(&mut Editor) -> Effect, before, 0, &mut undo),
            (Editor::redo, after.as_slice(), steps, &mut redo),
        ] {
            let revision = editors[0].document().revision();
            let start = Instant::now();
            let redrawn =
                editors.iter_mut().all(|editor| (0..steps).all(|_| action(black_box(&mut *editor)) == Effect::Redraw));
            let elapsed = start.elapsed();
            assert!(redrawn);
            for editor in editors.iter() {
                let doc = editor.document();
                assert_eq!(doc.revision(), revision + delta);
                assert_eq!(doc.items(), expected);
                assert_eq!(doc.crop(), crop);
                assert_eq!(editor.selected(), selected);
                assert_eq!(doc.history().undo_len(), depth);
                assert_eq!(doc.history().can_redo(), depth == 0);
            }
            if i >= warmup {
                times.push(elapsed.as_secs_f64() * 1_000.0);
            }
        }
    }
    report(&format!("undo_{name}"), undo);
    report(&format!("redo_{name}"), redo);
}

fn undo_splice() {
    // Time eight independent single-step histories per sample to amortize the clock.
    for (layers, points) in [(32, 32), (1024, 2048)] {
        let mut doc = fixture(layers);
        let before = doc.items().to_vec();
        let stroke =
            Shape::Pen { points: (0..points).map(|i| Point::new(f64::from(i) / 4.0, f64::from(i % 31))).collect() };
        let id = doc.add(stroke, Style::default());
        let with_stroke = doc.items().to_vec();
        let mut inserted = vec![Editor::with_document(doc); 8];
        replay_history(&format!("insert_pen_{layers}"), &mut inserted, &before, 1, 1);

        // Start with empty history so undoing the deletion restores a loaded stroke.
        let saved = inserted[0].document();
        let mut doc = Document::from_parts(saved.size(), with_stroke.clone(), saved.crop()).unwrap();
        assert!(doc.remove(id));
        assert_eq!(doc.items(), before);
        let mut deleted = vec![Editor::with_document(doc); 8];
        replay_history(&format!("delete_pen_{layers}"), &mut deleted, &with_stroke, 1, 1);
    }
}

fn undo_stroke_edits() {
    // As in undo_splice, each sample traverses eight independent editors.
    for (layers, points) in [(32, 32), (1024, 2048)] {
        let original = fixture(layers);
        let before = original.items();
        let path = || (0..points).map(|i| Point::new(f64::from(i) / 4.0, f64::from(i % 31))).collect();
        let replay = |name: &str, doc: Document, start: &[Annotation], steps, delta| {
            assert_eq!(doc.crop(), original.crop());
            let mut editors = vec![Editor::with_document(doc); 8];
            replay_history(&format!("{name}_{layers}"), &mut editors, start, steps, delta);
        };
        let style = Style::default();
        let mut doc = original.clone();
        let id = doc.add(Shape::Pen { points: path() }, style);
        assert!(doc.update(id, |a| a.shape = a.shape.translated(1.0, 0.0)));
        replay("pen_nudge", doc, before, 2, 2);

        // Load the stroke without history. Restore the crop before the
        // timed traversal so both endpoints have the same visible rect.
        let mut doc = original.clone();
        let id = doc.add(Shape::Highlighter { points: path() }, style);
        let loaded = doc.items().to_vec();
        let mut doc = Document::from_parts(doc.size(), loaded.clone(), doc.crop()).unwrap();
        assert!(doc.remove(id));
        assert!(doc.set_crop(None) && doc.set_crop(original.crop()));
        assert_eq!(doc.items(), before);
        replay("delete_marker_crop", doc, &loaded, 3, 3);

        let mut doc = original.clone();
        let id = doc.add(Shape::Highlighter { points: path() }, style);
        assert_eq!(doc.add_many(redaction_row(20.0, 8), style).len(), 8);
        assert!(doc.bring_to_front(id));
        replay("marker_batch8_order", doc, before, 3, 11);

        let mut doc = original.clone();
        doc.add(Shape::Pen { points: path() }, style);
        assert!(doc.clear());
        assert!(doc.items().is_empty());
        replay("pen_clear", doc, before, 2, layers as u64 + 3);
    }
}

fn undo_stroke_splices() {
    for (layers, points) in [(32, 32), (1024, 2048)] {
        let original = fixture(layers);
        let before = original.items();
        let style = Style::default();
        let path = || (0..points).map(|i| Point::new(f64::from(i) / 4.0, f64::from(i % 31))).collect();
        let badge = || Shape::Step { center: Point::new(120.0, 80.0) };
        let replay = |name: &str, doc: Document, start: &[Annotation]| {
            let mut editors = vec![Editor::with_document(doc); 8];
            replay_history(&format!("{name}_{layers}"), &mut editors, start, 2, 2);
        };

        // Cross the badge with the pen still live, then with the pen detached.
        let mut doc = original.clone();
        doc.add(Shape::Pen { points: path() }, style);
        doc.add(badge(), style);
        replay("pen_badge", doc, before);

        let mut doc = original.clone();
        doc.add(badge(), style);
        doc.add(Shape::Pen { points: path() }, style);
        replay("badge_pen", doc, before);

        // Load both items with no insertion history. Delete them from the top.
        let mut doc = original.clone();
        let step = doc.add(badge(), style);
        let marker = doc.add(Shape::Highlighter { points: path() }, style);
        let loaded = doc.items().to_vec();
        let mut doc = Document::from_parts(doc.size(), loaded.clone(), doc.crop()).unwrap();
        assert!(doc.remove(marker) && doc.remove(step));
        assert_eq!(doc.items(), before);
        replay("delete_marker_badge", doc, &loaded);

        let mut doc = original.clone();
        doc.add(Shape::Highlighter { points: path() }, style);
        let first = before[0].clone();
        let after = Annotation { shape: first.shape.translated(1.0, 0.0), ..first.clone() };
        assert!(doc.execute(Command::Replace { before: first, after }));
        replay("marker_replace", doc, before);
    }
}

fn undo_stroke_pairs() {
    for (layers, long) in [(32, 32), (1024, 2048)] {
        let original = fixture(layers);
        let path = |len| (0..len).map(|i| Point::new(f64::from(i) / 4.0, f64::from(i % 31))).collect();
        let replay = |name: &str, doc: Document, start: &[Annotation]| {
            let mut editors = vec![Editor::with_document(doc); 8];
            replay_history(&format!("{name}_{layers}"), &mut editors, start, 2, 2);
        };
        for (order, pen, marker) in [("long_short", long, 8), ("short_long", 8, long), ("equal", long, long)] {
            let mut doc = original.clone();
            let first = doc.add(Shape::Pen { points: path(pen) }, Style::default());
            let second = doc.add(Shape::Highlighter { points: path(marker) }, Style::default());
            let loaded = doc.items().to_vec();
            replay(&format!("add_{order}"), doc, original.items());

            // Delete from the top of a freshly loaded document, reversing the order.
            let mut doc = Document::from_parts(original.size(), loaded.clone(), original.crop()).unwrap();
            assert!(doc.remove(second) && doc.remove(first));
            assert_eq!(doc.items(), original.items());
            replay(&format!("delete_{order}"), doc, &loaded);
        }
    }
}

fn undo_stroke_triples() {
    for (layers, long) in [(32, 32), (1024, 2048)] {
        let original = fixture(layers);
        let replay = |name: &str, doc: Document, start: &[Annotation]| {
            let mut editors = vec![Editor::with_document(doc); 8];
            replay_history(&format!("{name}_{layers}"), &mut editors, start, 3, 3);
        };
        for (order, lengths) in
            [("first", [long, 8, 8]), ("middle", [8, long, 8]), ("last", [8, 8, long]), ("equal", [long; 3])]
        {
            let mut doc = original.clone();
            let mut ids = Vec::new();
            for (index, len) in lengths.into_iter().enumerate() {
                let points = (0..len).map(|i| Point::new(f64::from(i) / 4.0, f64::from(i % 31))).collect();
                let shape = if index == 1 { Shape::Highlighter { points } } else { Shape::Pen { points } };
                ids.push(doc.add(shape, Style::default()));
            }
            let loaded = doc.items().to_vec();
            replay(&format!("add_triple_{order}"), doc, original.items());

            let mut doc = Document::from_parts(original.size(), loaded.clone(), original.crop()).unwrap();
            assert!(ids.into_iter().rev().all(|id| doc.remove(id)));
            assert_eq!(doc.items(), original.items());
            replay(&format!("delete_triple_{order}"), doc, &loaded);
        }
    }
}

fn undo_series() {
    const STEPS: usize = 64;
    // Individual changes advance the revision once each, with no enclosing batch.
    let replay = |name: &str, doc: Document, before: &[Annotation]| {
        replay_history(name, &mut [Editor::with_document(doc)], before, STEPS, STEPS as u64);
    };
    for layers in [32, 1024, 4096] {
        let mut doc = fixture(layers);
        let before = doc.items().to_vec();
        for i in 0..STEPS {
            let center = Point::new(100.0 + 32.0 * (i % 16) as f64, 80.0 + 32.0 * (i / 16) as f64);
            doc.add(Shape::Step { center }, Style::default());
        }
        let added = doc.items().to_vec();
        assert_eq!(&added[..layers], before);
        let mut loaded = Document::from_parts(doc.size(), added.clone(), doc.crop()).unwrap();
        replay(&format!("add_series_{layers}"), doc, &before);

        // Reload to measure only the top-down deletions, each a separate step.
        for item in added[layers..].iter().rev() {
            assert!(loaded.remove(item.id));
        }
        assert_eq!(loaded.items(), before);
        replay(&format!("delete_series_{layers}"), loaded, &added);
    }

    // Control: adjacent layers from the original document have gaps between IDs.
    let mut doc = fixture(1024);
    let before = doc.items().to_vec();
    for item in before.iter().rev().take(STEPS) {
        assert!(doc.remove(item.id));
    }
    assert_eq!(doc.items(), &before[..before.len() - STEPS]);
    replay("delete_sparse_1024", doc, &before);
}

fn redaction_row(y: f64, width: usize) -> Vec<Shape> {
    (0..width)
        .map(|j| Shape::Redact { rect: Rect::new(32.0 + 30.0 * j as f64, y, 24.0, 6.0), mode: RedactMode::Blur })
        .collect()
}

fn undo_interleaved() {
    const PAIRS: usize = 32;
    for layers in [32, 1024, 4096] {
        let original = fixture(layers);
        let before = original.items();
        let replay = |name: &str, doc: Document, start: &[Annotation], revisions: u64| {
            let mut editor = Editor::with_document(doc);
            let id = before[layers / 2].id;
            assert_eq!(editor.select(Some(id)), Effect::Redraw);
            assert_eq!(editor.selected(), Some(id));
            replay_history(&format!("{name}_{layers}"), &mut [editor], start, PAIRS * 2, PAIRS as u64 * revisions);
        };
        let style = Style::default();
        let mut doc = original.clone();
        for i in 0..PAIRS {
            let center = Point::new(32.0 + i as f64 * 24.0, 80.0);
            let id = doc.add(Shape::Step { center }, style);
            assert!(doc.update(id, |a| a.shape = a.shape.translated(1.0, 0.0)));
        }
        let added = doc.items().to_vec();
        replay("add_nudge", doc, before, 2);

        // Reload with no history. Alternating crops end on the original crop.
        let mut doc = Document::from_parts(original.size(), added.clone(), original.crop()).unwrap();
        for (i, item) in added[layers..].iter().rev().enumerate() {
            assert!(doc.remove(item.id));
            assert!(doc.set_crop(if i % 2 == 0 { None } else { original.crop() }));
        }
        assert_eq!(doc.items(), before);
        assert_eq!(doc.crop(), original.crop());
        replay("delete_crop", doc, &added, 2);

        let mut doc = original.clone();
        for i in 0..PAIRS {
            let ids = doc.add_many(redaction_row(10.0 + 8.0 * i as f64, 8), style);
            assert!(doc.bring_to_front(ids[0]));
        }
        replay("batch8_order", doc, before, 10);

        // Control for the cost of tracking history across replacements alone.
        let mut doc = original.clone();
        let id = before[layers / 2 + 1].id;
        for _ in 0..PAIRS * 2 {
            assert!(doc.update(id, |a| a.shape = a.shape.translated(1.0, 0.0)));
        }
        replay("nudge_only", doc, before, 2);
    }
}

fn batch_history(mut doc: Document, steps: usize, width: usize, mixed: bool) -> (Editor, u64) {
    let style = Style::default();
    let mut delta = 0;
    for i in 0..steps {
        let y = 10.0 + 8.0 * i as f64;
        if mixed && i % 2 == 1 {
            doc.add(Shape::Step { center: Point::new(16.0, y) }, style);
            delta += 1;
        } else {
            let masks = redaction_row(y, width);
            assert_eq!(doc.add_many(masks, style).len(), width);
            delta += width as u64 + 1;
        }
    }
    (Editor::with_document(doc), delta)
}

fn undo_batch_selection() {
    const STEPS: usize = 64;
    for layers in [32, 1024, 4096] {
        let doc = fixture(layers);
        let before = doc.items();
        let (editor, delta) = batch_history(doc.clone(), STEPS, 8, false);
        // Select after building the history, as when picking a background
        // layer after smart redaction. Keep an unselected control per size.
        for (name, index) in
            [("none", None), ("first", Some(0)), ("middle", Some(layers / 2)), ("last", Some(layers - 1))]
        {
            let mut editor = editor.clone();
            let id = index.map(|i| before[i].id);
            editor.select(id);
            assert_eq!(editor.selected(), id);
            replay_history(&format!("batch8_{name}_{layers}"), &mut [editor], before, STEPS, delta);
        }
    }
}

fn undo_batches() {
    const STEPS: usize = 64;
    for layers in [32, 1024, 4096] {
        let original = fixture(layers);
        let before = original.items();
        for (name, width, mixed) in [("batch1", 1, false), ("batch8", 8, false), ("mixed8", 8, true)] {
            let (editor, delta) = batch_history(original.clone(), STEPS, width, mixed);
            replay_history(&format!("{name}_{layers}"), &mut [editor], before, STEPS, delta);
        }

        // Reverse the direction: undo restores the clear, then the individual layers.
        if layers >= STEPS {
            let mut doc = original.clone();
            for item in before.iter().rev().take(STEPS - 1) {
                assert!(doc.remove(item.id));
            }
            assert!(doc.clear());
            assert!(doc.items().is_empty());
            replay_history(
                &format!("delete_clear_{layers}"),
                &mut [Editor::with_document(doc)],
                before,
                STEPS,
                layers as u64 + 1,
            );
        }
    }
}

fn undo_selection() {
    for layers in [32, 1024, 4096] {
        let mut doc = fixture(layers);
        let before = doc.items().to_vec();
        // The rotated fixture has a rectangle just above its midpoint.
        let target = &before[layers / 2 + 1];
        let mut editor = Editor::with_document(doc.clone());
        editor.select(Some(target.id));
        for _ in 0..64 {
            assert_eq!(editor.handle(Input::Key { key: Key::Nudge(1, 0), shift: false }), Effect::Redraw);
        }
        assert_eq!(editor.document().get(target.id).unwrap().shape, target.shape.translated(64.0, 0.0));
        for (position, index) in [("first", 0), ("middle", layers / 2), ("last", layers - 1)] {
            let id = before[index].id;
            assert_eq!(editor.select(Some(id)), Effect::Redraw);
            assert_eq!(editor.selected(), Some(id));
            history(&format!("other_{position}_{layers}"), editor.clone(), &before, 64);
        }

        // One step per editor, as in --undo-splice. Removing the new layer
        // must leave the previously topmost layer selected.
        doc.add(Shape::Step { center: Point::new(16.0, 16.0) }, Style::default());
        let mut editor = Editor::with_document(doc);
        let id = before.last().unwrap().id;
        assert_eq!(editor.select(Some(id)), Effect::Redraw);
        assert_eq!(editor.selected(), Some(id));
        replay_history(&format!("other_insert_{layers}"), &mut vec![editor; 8], &before, 1, 1);
    }
}

fn undo_redo() {
    for (layers, points) in [(32, 32), (1024, 2048)] {
        let doc = fixture(layers);
        let mut items = doc.items().to_vec();
        let item = items.last_mut().unwrap();
        let id = item.id;
        item.shape =
            Shape::Pen { points: (0..points).map(|i| Point::new(f64::from(i) / 4.0, f64::from(i % 31))).collect() };
        let mut editor = Editor::with_document(Document::from_parts(doc.size(), items.clone(), doc.crop()).unwrap());
        editor.select(Some(id));
        for _ in 0..64 {
            assert_eq!(editor.handle(Input::Key { key: Key::Nudge(1, 0), shift: false }), Effect::Redraw);
        }
        assert_eq!(editor.document().get(id).unwrap().shape, items.last().unwrap().shape.translated(64.0, 0.0));
        history(&format!("nudge_{layers}"), editor, &items, 64);
    }
    let mut doc = fixture(1024);
    let mut editor = Editor::with_document(doc.clone());
    let masks: Vec<_> =
        (0..512).map(|i| Rect::new(f64::from(i % 32) * 30.0, f64::from(i / 32) * 30.0, 24.0, 18.0)).collect();
    assert_eq!(editor.add_redactions(&masks, RedactMode::Blur), (512, Effect::Redraw));
    let (prefix, added) = editor.document().items().split_at(1024);
    assert_eq!(prefix, doc.items());
    assert_eq!(added.len(), masks.len());
    for (item, &rect) in added.iter().zip(&masks) {
        assert_eq!(item.shape, Shape::Redact { rect, mode: RedactMode::Blur });
    }
    history("masks_512", editor, doc.items(), 1);

    let before = doc.items().to_vec();
    assert!(doc.clear());
    assert!(doc.items().is_empty());
    history("clear_1024", Editor::with_document(doc), &before, 1);
}

#[cfg(target_os = "macos")]
fn native() {
    use lumora_capture::image::{from_bgra, try_bgra_pixels};
    use lumora_ui::editor::flatten_document;
    use objc2::rc::autoreleasepool;

    let doc = fixture(96);
    let stripes = [32, 32, 32, 255, 224, 224, 224, 255].repeat(960 * 1080);
    let base = from_bgra(1920, 1080, &stripes).unwrap();
    let read = |d: &Document| {
        autoreleasepool(|_| {
            let image = flatten_document(&base, 2.0, d).unwrap();
            let (w, h, pixels) = try_bgra_pixels(&image).unwrap();
            assert_eq!((w, h), (1280, 720));
            pixels
        })
    };
    // A mask crossing the crop's left edge must still obscure the stripes.
    // A second, fully clipped mask must leave all output pixels unchanged.
    let mut masks = Document::new(doc.size());
    masks.set_crop(doc.crop());
    let plain = read(&masks);
    for mode in [RedactMode::Pixelate, RedactMode::Blur] {
        let mut test = masks.clone();
        test.add(Shape::Redact { rect: Rect::new(40.0, 0.0, 120.0, 540.0), mode }, Style::default());
        let masked = read(&test);
        let row = 360 * 1280 * 4;
        assert_ne!(&masked[row..row + 256], &plain[row..row + 256]);
        assert_eq!(&masked[row + 800..row + 864], &plain[row + 800..row + 864]);
        test.add(Shape::Redact { rect: Rect::new(800.0, 80.0, 90.0, 90.0), mode }, Style::default());
        assert!(read(&test) == masked);
    }
    let compose = || autoreleasepool(|_| flatten_document(&base, 2.0, &doc).unwrap());
    let (w, h, pixels) = try_bgra_pixels(&compose()).unwrap();
    assert_eq!((w, h), (1280, 720));
    assert!(pixels != plain);
    // Paired runs compare both builds byte-for-byte. Only create new
    // files, and keep all readback and I/O outside the timed interval.
    if let Some(path) = std::env::var_os("LUMORA_BENCH_EDITOR_PIXELS") {
        use std::io::Write;
        std::fs::File::create_new(path).unwrap().write_all(&pixels).unwrap();
    }
    measure("flatten_2x_96", compose, |image| {
        let (width, height, actual) = try_bgra_pixels(&image).unwrap();
        assert_eq!((width, height), (w, h));
        assert!(actual == pixels);
    });
}

fn main() {
    println!("metric\tsamples\tp50_ms\tp95_ms");
    if std::env::args().any(|s| s == "--layer-reconcile") {
        for count in [32, 1024] {
            reconcile_layers(count, &["back", "front", "block", "splice", "mixed", "style"]);
        }
        return;
    }
    if std::env::args().any(|s| s == "--layer-structural") {
        let cases = [
            "remove_two",
            "insert_two",
            "remove_insert",
            "insert_remove",
            "insert_move",
            "move_remove",
            "remove_move",
            "move_insert",
            "badge_remove",
            "badge_remove_two",
            "badge_insert_two",
            "badge_remove_insert",
            "badge_insert_remove",
            "badge_insert_move",
            "badge_move_remove",
            "badge_remove_move",
            "badge_move_insert",
        ];
        for count in [32, 1024] {
            reconcile_layers(count, &cases);
        }
        return;
    }
    if std::env::args().any(|s| s == "--layer-badge-style") {
        let cases = [
            "style_remove",
            "remove_style",
            "style_insert",
            "insert_style",
            "style_renumber",
            "renumber_style",
            "style_removed",
            "style_added",
        ];
        for count in [32, 1024] {
            reconcile_layers(count, &cases);
        }
        return;
    }
    if std::env::args().any(|s| s == "--layer-replay") {
        for (count, batch) in [(0, 1), (0, 8), (0, 32), (32, 32), (32, 33), (1024, 32)] {
            tail_layers(count, batch);
        }
        return;
    }
    if std::env::args().any(|s| s == "--layer-tail") {
        for count in [32, 1024] {
            for batch in [1, 8] {
                tail_layers(count, batch);
            }
        }
        return;
    }
    if std::env::args().any(|s| s == "--layer-stroke-snap") {
        stroke_snap("highlighter_snap_horizontal", 0.0);
        stroke_snap("highlighter_snap_diagonal", 1.0);
        return;
    }
    if std::env::args().any(|s| s == "--layer-stroke-growth") {
        for points in [80, 960] {
            stroke_layers(Tool::Pen, "pen", points, true);
            stroke_layers(Tool::Highlighter, "highlighter", points, true);
        }
        stroke_growth(Tool::Pen, "pen");
        stroke_growth(Tool::Highlighter, "highlighter");
        return;
    }
    let live = std::env::args().any(|s| s == "--layer-stroke-live");
    if live || std::env::args().any(|s| s == "--layer-stroke") {
        for points in [32, 1024] {
            stroke_layers(Tool::Pen, "pen", points, live);
            stroke_layers(Tool::Highlighter, "highlighter", points, live);
        }
        return;
    }
    if std::env::args().any(|s| s == "--layers") {
        for count in [32, 1024] {
            live_layers(count, layer_pass, ["layers_full", "layers_single"]);
        }
        return;
    }
    if std::env::args().any(|s| s == "--layer-order") {
        for count in [32, 1024] {
            live_layers(count, order_pass, ["order_full", "order_move"]);
        }
        return;
    }
    if std::env::args().any(|s| s == "--layer-splice") {
        for count in [32, 1024] {
            for (edit, names) in [
                (Splice::Append, ["append_full", "append_single"]),
                (Splice::Badge, ["badge_full", "badge_single"]),
                (Splice::Delete, ["delete_full", "delete_single"]),
                (Splice::Renumber, ["renumber_full", "renumber_cached"]),
            ] {
                live_layers(count, |n, single, check| splice_pass(n, edit, single, check), names);
            }
        }
        return;
    }
    if std::env::args().any(|s| s == "--layer-text") {
        for count in [32, 1024] {
            for (edit, names) in [
                (TextEdit::Confirm, ["confirm_full", "confirm_single"]),
                (TextEdit::Replace, ["replace_full", "replace_single"]),
                (TextEdit::Clear, ["clear_full", "clear_single"]),
            ] {
                live_layers(count, |n, single, check| text_pass(n, edit, single, check), names);
            }
        }
        return;
    }
    if std::env::args().any(|s| s == "--layer-finish") {
        for count in [32, 1024] {
            for (edit, names) in [
                (Finish::Release, ["release_full", "release_sync"]),
                (Finish::Adjust, ["adjust_full", "adjust_sync"]),
                (Finish::Crop, ["crop_full", "crop_sync"]),
            ] {
                live_layers(count, |n, single, check| finish_pass(n, edit, single, check), names);
            }
        }
        return;
    }
    if std::env::args().any(|s| s == "--undo-splice") {
        return undo_splice();
    }
    if std::env::args().any(|s| s == "--undo-stroke-edits") {
        return undo_stroke_edits();
    }
    if std::env::args().any(|s| s == "--undo-stroke-splices") {
        return undo_stroke_splices();
    }
    if std::env::args().any(|s| s == "--undo-stroke-pairs") {
        return undo_stroke_pairs();
    }
    if std::env::args().any(|s| s == "--undo-stroke-triples") {
        return undo_stroke_triples();
    }
    if std::env::args().any(|s| s == "--undo-series") {
        return undo_series();
    }
    if std::env::args().any(|s| s == "--undo-interleaved") {
        return undo_interleaved();
    }
    if std::env::args().any(|s| s == "--undo-batch-selection") {
        return undo_batch_selection();
    }
    if std::env::args().any(|s| s == "--undo-batches") {
        return undo_batches();
    }
    if std::env::args().any(|s| s == "--undo-selection") {
        return undo_selection();
    }
    if std::env::args().any(|s| s == "--undo-redo") {
        return undo_redo();
    }
    editor(32);
    editor(1024);
    #[cfg(target_os = "macos")]
    native();
}
