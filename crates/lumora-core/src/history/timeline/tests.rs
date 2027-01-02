use super::*;
use crate::history::{CaptureSource, FileMeta};
use Change::{Added, Context, Removed};

fn shot(name: &str, time: u64, app: &str, title: &str) -> HistoryItem {
    let mut row = HistoryItem::new(
        std::env::temp_dir().join(format!("virtual-timeline-{name}.png")),
        ItemKind::Screenshot,
        FileMeta { created: time, modified: time, len: 3 },
    );
    row.source = CaptureSource::from_window(app.into(), title.into());
    row
}

#[test]
fn scoped_series_sorts_ties_and_reanchors_without_leaking_other_sections() {
    let selected = shot("b", 3, "Notes", " List ");
    let mut other = shot("other", 4, "Mail", "List");
    other.details.title = "List".into();
    let mut archived = shot("archived", 5, "Notes", "List");
    archived.archived = true;
    let mut doc = shot("doc", 1, "Notes", "List");
    doc.kind = ItemKind::Document;
    let mut movie = shot("recording", 2, "Notes", "List");
    movie.kind = ItemKind::Recording;
    let rows = Rc::new(vec![
        shot("last", 8, "Notes", "List"),
        other,
        selected.clone(),
        doc,
        movie,
        archived.clone(),
        shot("a", 3, "Notes", "List"),
        shot("early", 2, "Notes", "List"),
        shot("renamed", 6, "Notes", "Other"),
        shot("untitled", 9, "Notes", ""),
        shot("unknown", 10, "", "List"),
    ]);
    let mut timeline = Timeline::new(rows.clone(), &selected.path).unwrap();
    assert_eq!(timeline.scope(), Scope::Window);
    assert_eq!(timeline.moments().map(|r| r.created_at).collect::<Vec<_>>(), [2, 3, 3, 8]);
    assert_eq!(timeline.position(), 1);
    assert_eq!(timeline.pair(), (&rows[6], Some(&selected)));
    timeline.select_pair(2);
    timeline.select_pair(usize::MAX);
    assert_eq!(timeline.pair(), (&selected, Some(&rows[0])));
    timeline.set_scope(Scope::Application);
    assert_eq!(timeline.position(), 1);
    assert_eq!(timeline.moments().map(|r| r.created_at).collect::<Vec<_>>(), [2, 3, 3, 6, 8, 9]);
    let archive = Timeline::new(rows.clone(), &archived.path).unwrap();
    assert_eq!(archive.comparison(), Comparison::Single);
    assert_eq!(archive.pair(), (&archived, None));
    assert_eq!(Timeline::new(rows.clone(), &rows[3].path).err(), Some(Error::SelectScreenshot));
}

#[test]
fn missing_app_or_title_only_enables_known_scope_ambiguous_paths_are_excluded() {
    let app = shot("app", 1, "Editor", "");
    let title = shot("title", 3, "", "draft");
    let mut empty = shot("missing", 4, " ", " ");
    empty.details.title = "draft".into();
    let dup = shot("dup", 2, "Editor", "draft");
    let rows = Rc::new(vec![app.clone(), title.clone(), empty.clone(), dup.clone(), dup.clone()]);
    let mut t = Timeline::new(rows.clone(), &app.path).unwrap();
    t.set_scope(Scope::Window);
    assert_eq!(t.scope(), Scope::Application);
    assert!(!t.supports(Scope::Window));
    assert_eq!(t.pair_count(), 0);
    let t = Timeline::new(rows.clone(), &title.path).unwrap();
    assert!(!t.supports(Scope::Application));
    assert_eq!(Timeline::new(rows.clone(), &empty.path).err(), Some(Error::NoSource));
    assert_eq!(Timeline::new(rows, &dup.path).err(), Some(Error::Ambiguous));
}

#[test]
fn missing_text_is_never_an_insertion_or_deletion() {
    for absent in [None, Some(""), Some(" \t\n")] {
        assert_eq!(compare(absent, Some("a")), Comparison::Missing { earlier: true, later: false });
        assert_eq!(compare(Some("b"), absent), Comparison::Missing { earlier: false, later: true });
        assert_eq!(compare(absent, absent), Comparison::Missing { earlier: true, later: true });
    }
    assert_eq!(compare(Some("a\r\nb\r\n"), Some("a\nb")), Comparison::Unchanged);
    assert_eq!(compare(Some("a\rb\r"), Some("a\nb")), Comparison::Unchanged);
}

#[test]
fn realigns_after_insertions_and_keeps_unicode_whitespace_and_repeated_context() {
    let a = "Ω\n保留\n🚀\n\n  end\n保留";
    let b = "new\nΩ\n保留\n更新\n\nend\n保留";
    let Comparison::Lines(rows) = compare(Some(a), Some(b)) else { panic!() };
    let actual: Vec<_> = rows.iter().map(|line| (line.change, line.text)).collect();
    assert_eq!(
        actual,
        [
            (Added, "new"),
            (Context, "Ω"),
            (Context, "保留"),
            (Removed, "🚀"),
            (Added, "更新"),
            (Context, ""),
            (Removed, "  end"),
            (Added, "end"),
            (Context, "保留")
        ]
    );
}

// A small independent scalar DP checks both minimality and reconstruction.
fn check_alignment(a: &str, b: &str) {
    let right: Vec<_> = b.lines().collect();
    let mut lengths = vec![0; right.len() + 1];
    for line in a.lines() {
        let mut diagonal = 0;
        for (i, &other) in right.iter().enumerate() {
            let previous = lengths[i + 1];
            lengths[i + 1] = if line == other { diagonal + 1 } else { previous.max(lengths[i]) };
            diagonal = previous;
        }
    }
    let result = compare(Some(a), Some(b));
    if a == b {
        assert_eq!(result, Comparison::Unchanged);
        return;
    }
    let Comparison::Lines(lines) = result else { panic!() };
    assert_eq!(lines.iter().filter(|l| l.change == Context).count(), lengths[right.len()]);
    for (exclude, expected) in [(Added, a), (Removed, b)] {
        let recovered = lines.iter().filter(|l| l.change != exclude).map(|l| l.text).collect::<Vec<_>>();
        assert_eq!(recovered.join("\n"), expected);
    }
}

#[test]
fn exact_edits_match_scalar_reference_with_duplicates_and_cross_word_carries() {
    let short: Vec<_> = (1u32..32)
        .map(|n| (0..n.ilog2() + 1).map(|i| if n & (1 << i) != 0 { "a" } else { "b" }).collect::<Vec<_>>().join("\n"))
        .collect();
    for a in &short {
        for b in &short {
            check_alignment(a, b);
        }
    }
    let mut seed = 7u32;
    let mut sample = |n: usize| {
        (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 28).to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    for n in [63, 64, 65, 127, 128, 129, 257] {
        let (a, b) = (sample(n + 4), sample(n));
        check_alignment(&a, &b);
        check_alignment(&b, &a);
    }
}
