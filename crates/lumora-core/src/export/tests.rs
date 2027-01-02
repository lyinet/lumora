use super::*;
use crate::history::{FileMeta, Filter, HistorySearch};
use serde_json::{json, Value};
use std::fs;
use std::rc::Rc;
use std::sync::atomic::AtomicU64;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static ID: AtomicU64 = AtomicU64::new(0);
        let id = ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("lumora-export-test-{}-{id}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("out")).unwrap();
        Self(root)
    }

    fn out(&self) -> PathBuf {
        self.0.join("out")
    }

    fn source(&self, name: &str, bytes: &[u8]) -> ExportSource {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        let kind = if classify(&path) == Some(FileClass::Image) { ItemKind::Screenshot } else { ItemKind::Recording };
        let meta = FileMeta::of(&path).unwrap();
        ExportSource::from_item(&HistoryItem::new(path, kind, meta)).unwrap()
    }

    fn manifest(&self) -> Value {
        serde_json::from_slice(&fs::read(self.out().join("Lumora Export.json")).unwrap()).unwrap()
    }

    fn outputs(&self) -> usize {
        fs::read_dir(self.out()).unwrap().count()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn drain(queue: &mut ExportQueue) {
    while let Some(batch) = queue.start_next() {
        let result = batch.run(|| {});
        queue.finish(result);
    }
    assert!(queue.is_idle());
    let (done, total) = queue.progress();
    assert_eq!(done, total);
    assert_eq!(done, queue.saved() + queue.cancelled() + queue.failed().len());
}

fn package_shot(d: &Scratch, name: &str, data: &[u8]) -> HistoryItem {
    let path = d.source(name, data).path;
    let meta = FileMeta::of(&path).unwrap();
    HistoryItem::new(path, ItemKind::Screenshot, meta)
}

fn package_selection(items: Vec<HistoryItem>) -> ScreenshotPackage {
    let mut search = HistorySearch::new(Rc::new(items), Filter::All, "");
    search.set_all_selected(true);
    search.screenshot_package()
}

#[test]
fn package_writes_independent_files_full_ocr_and_relative_manifest_without_clobbering() {
    let d = Scratch::new();
    let mut first = package_shot(&d, "first/截图.png", b"first bytes");
    first.details.title = "../custom/title".into();
    first.details.note = "note with \n\"quotes\" and 繁體".into();
    first.ocr_text = Some("全文\t\r\nOCR".repeat(400));
    first.document = Some(d.0.join("first/截图.lumora"));
    first.tags.insert("not exported".into());
    let second = package_shot(&d, "second/截图.png", b"second bytes");
    let mut movie = second.clone();
    movie.kind = ItemKind::Recording;
    movie.path = d.0.join("other.mov");
    let mut doc = second.clone();
    doc.kind = ItemKind::Document;
    doc.path = first.document.clone().unwrap();
    let package = package_selection(vec![first.clone(), first.clone(), movie, second, doc]);
    assert_eq!((package.item_count(), package.skipped()), (2, 2));
    let debug = format!("{package:?}");
    for private in ["截图", "custom", "note", "全文", "first"] {
        assert!(!debug.contains(private));
    }
    fs::write(d.out().join("Lumora"), "occupied").unwrap();
    fs::create_dir(d.out().join("Lumora (2)")).unwrap();
    let report = package.clone().write(&d.out()).unwrap();
    assert_eq!(
        report,
        PackageReport { folder: "Lumora (3)".into(), saved: 2, skipped: 2, renamed: 1, without_text: 1 }
    );
    assert_eq!(package.write(&d.out()).unwrap().folder, "Lumora (4)");
    assert_eq!(fs::read(d.out().join("Lumora")).unwrap(), b"occupied");
    let folder = d.out().join(report.folder);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 5);
    fs::write(&first.path, b"changed after export").unwrap();
    assert_eq!(fs::read(folder.join("截图.png")).unwrap(), b"first bytes");
    assert_eq!(fs::read(folder.join("截图 (2).png")).unwrap(), b"second bytes");
    let raw = fs::read_to_string(folder.join("manifest.json")).unwrap();
    assert!(!raw.contains(&*d.0.to_string_lossy()) && !raw.contains("not exported") && !raw.contains("lumora_doc"));
    let manifest: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(manifest.as_array().unwrap().len(), 2);
    assert_eq!(manifest[0]["file_name"], "截图.png");
    assert_eq!(manifest[0]["text_file"], "截图.txt");
    assert_eq!(manifest[0]["title"], first.details.title);
    assert_eq!(manifest[0]["note"], first.details.note);
    assert_eq!(manifest[0]["created_at"], first.created_at);
    assert_eq!(manifest[0]["ocr_text"], first.ocr_text.as_deref().unwrap());
    assert_eq!(fs::read_to_string(folder.join("截图.txt")).unwrap(), first.ocr_text.unwrap());
    assert_eq!(manifest[1]["title"], "截图.png");
    assert_eq!(manifest[1]["note"], "");
    assert_eq!(manifest[1]["file_name"], "截图 (2).png");
    assert_eq!(manifest[1]["text_file"], "截图 (2).txt");
    assert_eq!(manifest[1]["ocr_text"], Value::Null);
    assert!(fs::read(folder.join("截图 (2).txt")).unwrap().is_empty());
}

#[test]
fn package_distinguishes_empty_unsupported_and_invalid_destination() {
    let d = Scratch::new();
    assert_eq!(package_selection(vec![]).write(&d.out()), Err(PackageError::Empty));
    let shot = package_shot(&d, "saved.png", b"data");
    let mut doc = shot.clone();
    doc.path = d.0.join("saved.lumora");
    doc.kind = ItemKind::Document;
    assert_eq!(package_selection(vec![doc]).write(&d.out()), Err(PackageError::NoScreenshots));
    assert_eq!(package_selection(vec![shot.clone()]).write(&shot.path), Err(PackageError::Destination));
    assert_eq!(fs::read(&shot.path).unwrap(), b"data");
    assert_eq!(d.outputs(), 0);
}

#[cfg(unix)]
#[test]
fn package_rejects_identical_timestamp_replacement_and_rolls_back_earlier_files() {
    let d = Scratch::new();
    let first = package_shot(&d, "valid.png", b"first");
    let mut second = package_shot(&d, "stale.png", b"old");
    second.ocr_text = Some("original text".into());
    let package = package_selection(vec![first.clone(), second.clone()]);
    let stamp = fs::metadata(&second.path).unwrap().modified().unwrap();
    let replacement = d.0.join("new.png");
    fs::write(&replacement, b"new").unwrap();
    fs::File::options().write(true).open(&replacement).unwrap().set_modified(stamp).unwrap();
    fs::rename(&replacement, &second.path).unwrap();
    assert_eq!(package.clone().write(&d.out()), Err(PackageError::Source));
    assert_eq!(d.outputs(), 0);
    fs::remove_file(&second.path).unwrap();
    assert_eq!(package.clone().write(&d.out()), Err(PackageError::Source));
    std::os::unix::fs::symlink(&first.path, &second.path).unwrap();
    assert_eq!(package.write(&d.out()), Err(PackageError::Source));
    assert_eq!(fs::read(first.path).unwrap(), b"first");
    assert_eq!(d.outputs(), 0);
}

#[test]
fn package_manifest_tracks_collision_of_text_names_and_empty_ocr() {
    let d = Scratch::new();
    let mut one = package_shot(&d, "A/n.png", b"one");
    one.ocr_text = Some(String::new());
    let mut two = package_shot(&d, "B/n.PNG", b"two");
    two.ocr_text = Some("two".into());
    let report = package_selection(vec![one, two]).write(&d.out()).unwrap();
    assert_eq!(report.renamed, 1);
    let folder = d.out().join(report.folder);
    let rows: Value = serde_json::from_slice(&fs::read(folder.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(rows[0]["ocr_text"], "");
    assert_eq!(rows[0]["text_file"], "n.txt");
    assert_eq!(rows[1]["text_file"], "n (2).txt");
    assert_eq!(fs::read(folder.join("n (2).txt")).unwrap(), b"two");
    assert!(fs::read(folder.join("n.txt")).unwrap().is_empty());
}

#[test]
fn selection_is_ordered_unique_and_never_exports_sidecars_or_documents() {
    let item = |name: &str, kind| HistoryItem::new(name.into(), kind, FileMeta { len: 7, modified: 2, created: 1 });
    let mut screenshot = item("z.PNG", ItemKind::Screenshot);
    screenshot.document = Some("z.lumora".into());
    screenshot.ocr_text = Some("selected".repeat(1000));
    let items = [
        screenshot.clone(),
        screenshot,
        item("original.lumora", ItemKind::Document),
        item("other.lumora", ItemKind::Screenshot),
        item("b.png", ItemKind::Recording),
        item("a.MOV", ItemKind::Recording),
        item("a.events.json", ItemKind::Recording),
        item(".pending.mp4", ItemKind::Recording),
        item("skip.png", ItemKind::Screenshot),
    ];
    let mut paths: HashSet<_> = items.iter().take(items.len() - 1).map(|i| i.path.clone()).collect();
    paths.insert("unknown.png".into());
    let selected = selected_sources(&items, paths);
    assert_eq!(selected.iter().map(ExportSource::path).collect::<Vec<_>>(), [Path::new("z.PNG"), Path::new("a.MOV")]);
    assert!(selected_sources(&items, HashSet::new()).is_empty());
}

#[test]
fn selection_preserves_first_row_spelling_and_eligibility() {
    let row = |path: &str, kind, len| HistoryItem::new(path.into(), kind, FileMeta { len, modified: 2, created: 1 });
    let items = [
        row("a//./b.PNG", ItemKind::Screenshot, 1),
        row("a/b.PNG", ItemKind::Screenshot, 2),
        row("c.png", ItemKind::Recording, 3),
        row("c.png", ItemKind::Screenshot, 4),
    ];
    for batch in [false, true] {
        let select = |name: &str| {
            let mut paths = HashSet::from([PathBuf::from(name)]);
            if batch {
                paths.insert("missing.png".into());
            }
            selected_sources(&items, paths)
        };
        let sources = select("a/b.PNG");
        assert_eq!(sources, [ExportSource::from_item(&items[0]).unwrap()]);
        assert_eq!(sources[0].path().as_os_str(), items[0].path.as_os_str());
        assert!(select("c.png").is_empty());
        assert!(select("missing.mov").is_empty());
    }
}

#[test]
fn selection_moves_exact_paths_into_the_snapshot() {
    let rows = ["one.png", "two.M4v"].map(|name| {
        let kind = if name == "one.png" { ItemKind::Screenshot } else { ItemKind::Recording };
        HistoryItem::new(name.into(), kind, FileMeta { len: 7, modified: 2, created: 1 })
    });
    for count in 1..=rows.len() {
        let paths: Vec<_> = rows[..count].iter().map(|item| item.path.clone()).collect();
        let storage: Vec<_> = paths.iter().map(|p| p.as_os_str().as_encoded_bytes().as_ptr()).collect();
        let sources = selected_sources(&rows, paths.into_iter().collect());
        assert_eq!(sources.len(), count);
        for (source, ptr) in sources.iter().zip(storage) {
            assert_eq!(source.path().as_os_str().as_encoded_bytes().as_ptr(), ptr);
        }
    }
}

#[test]
fn sparse_selection_preserves_prefix_first_rows_and_owned_paths() {
    let row = |path: &str, kind, len| HistoryItem::new(path.into(), kind, FileMeta { len, modified: len, created: 1 });
    let mut rows = vec![row("first.png", ItemKind::Screenshot, 1)];
    rows.extend((0..24).map(|i| row(&format!("other-{i}.png"), ItemKind::Screenshot, i)));
    rows.extend([
        row("shots//./alias.PNG", ItemKind::Screenshot, 11),
        row("shots/alias.PNG", ItemKind::Screenshot, 12),
        row("wrong.png", ItemKind::Recording, 13),
        row("wrong.png", ItemKind::Screenshot, 14),
        row("clip.MOV", ItemKind::Recording, 15),
        row("clip.MOV", ItemKind::Recording, 16),
    ]);
    let clip = PathBuf::from("clip.MOV");
    let storage = clip.as_os_str().as_encoded_bytes().as_ptr();
    let selected =
        HashSet::from([clip, "shots/alias.PNG".into(), "wrong.png".into(), "absent.png".into(), "first.png".into()]);
    let sources = selected_sources(&rows, selected);
    let expected = [0, 25, 29].map(|i| ExportSource::from_item(&rows[i]).unwrap());
    assert_eq!(sources, expected);
    assert_eq!(sources[1].path().as_os_str(), rows[25].path.as_os_str());
    assert_eq!(sources[2].path().as_os_str().as_encoded_bytes().as_ptr(), storage);
}

#[cfg(unix)]
#[test]
fn sparse_parent_lookup_matches_unix_aliases_and_non_utf8_directories() {
    use std::os::unix::ffi::OsStrExt;
    let row = |bytes: &[u8], len| {
        HistoryItem::new(
            std::ffi::OsStr::from_bytes(bytes).into(),
            ItemKind::Screenshot,
            FileMeta { len, modified: 2, created: 1 },
        )
    };
    let mut rows = vec![row(b"skip.png", 1); 16];
    rows.extend([
        row(b"/root/abcd\xff//./same.png", 2),
        row(b"/root/abcd\xff/same.png", 3),
        row(b"/root/second/same.png/.", 4),
        row(b"/root/third/same.png", 5),
    ]);
    let selected =
        HashSet::from([rows[17].path.clone(), "/root/second/same.png".into(), "/root//third/./same.png/".into()]);
    let actual = selected_sources(&rows, selected);
    assert_eq!(actual, [16, 18, 19].map(|i| ExportSource::from_item(&rows[i]).unwrap()));
    for (source, i) in actual.iter().zip([16, 18, 19]) {
        assert_eq!(source.path().as_os_str(), rows[i].path.as_os_str());
    }
}

#[test]
fn sparse_selection_falls_back_for_short_names_and_colliding_suffixes() {
    let row = |path| HistoryItem::new(path, ItemKind::Screenshot, FileMeta { len: 7, modified: 2, created: 1 });
    for tail in ["shared/same.png", "same.png"] {
        let mut rows = vec![row("unselected.png".into()); 48];
        rows.extend((0..10).map(|i| row(format!("folder-{i}-identical/{tail}").into())));
        let mut selected: HashSet<_> = rows[48..].iter().map(|item| item.path.clone()).collect();
        let expected: Vec<_> = rows[48..].iter().filter_map(ExportSource::from_item).collect();
        assert_eq!(selected_sources(&rows, selected.clone()), expected);
        selected.insert("a".into());
        assert_eq!(selected_sources(&rows, selected), expected);
    }
}

#[cfg(unix)]
#[test]
fn shared_endings_index_first_rows_in_history_order() {
    use crate::history::drain_indexed_primary;
    for template in [
        "shots/{}/Shared/same.PNG",
        "shots/{}/Shared/Images/same.PNG",
        "shots/{}/x/a/b/c/d/e/f/g/h/i/same.PNG",
        "shots/Lumora {} at 12.00.00.PNG",
    ] {
        let path = |n: usize| PathBuf::from(template.replace("{}", &format!("{n:05}")));
        let row = |path, kind, len| HistoryItem::new(path, kind, FileMeta { len, modified: len + 1, created: 1 });
        let mut rows = vec![row("unrelated.png".into(), ItemKind::Screenshot, 1); 64];
        // A suffix match alone cannot claim the selection.
        rows.push(row(PathBuf::from("other").join(path(8)), ItemKind::Screenshot, 2));
        for n in (0..12).rev() {
            let alias = path(n).to_str().unwrap().replace('/', "//./") + "/.";
            let kind = if n == 7 { ItemKind::Recording } else { ItemKind::Screenshot };
            rows.push(row(alias.into(), kind, 100 + n as u64));
            rows.push(row(path(n), ItemKind::Screenshot, 200 + n as u64));
        }
        let selected: HashSet<_> = (0..13).map(path).collect();
        let mut indexed = selected.clone();
        let hits = drain_indexed_primary(&rows, &mut indexed, ExportProbe::Index).expect("distinguishable paths");
        assert_eq!(hits.map(|(row, ..)| row.size_bytes).collect::<Vec<_>>(), (100..112).rev().collect::<Vec<_>>());
        assert!(indexed.is_empty());
        let sources = selected_sources(&rows, selected);
        let expected: Vec<_> = rows[65..].iter().step_by(2).filter_map(ExportSource::from_item).collect();
        assert_eq!(sources, expected);
        assert_eq!(sources.len(), 11);
        for (source, first) in sources.iter().zip(&expected) {
            assert_eq!(source.path().as_os_str(), first.path().as_os_str());
        }
    }
}

#[cfg(unix)]
#[test]
fn common_folder_checks_both_separators_and_non_utf8_names() {
    use std::os::unix::ffi::OsStrExt;
    let path = |bytes: &[u8]| PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
    let row = |bytes: &[u8], len| {
        HistoryItem::new(path(bytes), ItemKind::Screenshot, FileMeta { len, modified: len, created: 1 })
    };
    let mut rows = vec![row(b"x", 1); 20];
    rows.extend([
        row(b"root/alpha/SharedXsame.png", 2),
        row(b"root/bravoXShared/same.png", 3),
        row(b"root/char\xff//./Shared//same.png", 4),
        row(b"root/alpha/Shared/./same.png", 5),
        row(b"root/bravo/Shared/same.png/.", 6),
        row(b"root/end./Shared/same.png", 7),
    ]);
    let selected = HashSet::from([
        path(b"root/alpha/Shared/same.png/"),
        path(b"root/bravo//Shared/same.png"),
        path(b"root/char\xff/Shared/same.png"),
        path(b"root/end./Shared/same.png"),
    ]);
    let actual = selected_sources(&rows, selected);
    assert_eq!(actual, [22, 23, 24, 25].map(|i| ExportSource::from_item(&rows[i]).unwrap()));
}

#[cfg(unix)]
#[test]
fn deep_selection_matches_short_and_non_utf8_folders_across_aliases() {
    use crate::history::drain_indexed_primary;
    use std::os::unix::ffi::OsStrExt;
    let path = |bytes: &[u8]| PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
    let row = |bytes: &[u8], len| {
        HistoryItem::new(path(bytes), ItemKind::Screenshot, FileMeta { len, modified: len, created: 1 })
    };
    let rows = [
        row(b"a/01/X/YZsame.png", 1),
        row(b"a/01/XYY/Z/same.png", 2),
        row(b"a/01/X/../Z/same.png", 3),
        row(b"a/01/X/Q/Z/same.png", 4),
        row(b"a/long01/X/Y/Z/same.png", 5),
        row(b"a/d\xff//X/./Y//Z/same.png/.", 6),
        row(b"a/01/X/Y/Z/same.png", 7),
        row(b"a/d\xff/X/Y/Z/same.png", 8),
    ];
    let mut selected = HashSet::from([
        path(b"a/01//X/./Y/Z//same.png"),
        path(b"a/d\xff/X/Y/Z/same.png"),
        path(b"a/long02/X/Y/Z/same.png"),
    ]);
    let hits =
        drain_indexed_primary(&rows, &mut selected, ExportProbe::Index).expect("distinct two-byte directory keys");
    assert_eq!(hits.map(|(item, ..)| item.size_bytes).collect::<Vec<_>>(), [6, 7]);
    assert!(selected.is_empty());
}

#[cfg(unix)]
#[test]
fn deep_collision_limit_restores_every_request() {
    use crate::history::drain_indexed_primary;
    // An ordinary bucket overflows at nine distinct paths. A shifted
    // directory key falls back on the first distinct collision.
    for (count, suffix) in [(9, ""), (2, "-processed")] {
        let mut selected: HashSet<_> =
            (0..count).map(|i| PathBuf::from(format!("{i}/0012{suffix}/x/y/same.png"))).collect();
        selected.insert(format!("0/0034{suffix}/x/y/same.png").into());
        let original = selected.clone();
        assert!(drain_indexed_primary(&[], &mut selected, ExportProbe::Index).is_none());
        assert_eq!(selected, original);
    }
}

#[cfg(unix)]
#[test]
fn common_directory_ending_keeps_export_in_history_order() {
    use crate::history::drain_indexed_primary;
    for tail in ["Shared/same.png", "Shared/Images/same.png"] {
        let mut selected: HashSet<_> = (0..10).map(|i| PathBuf::from(format!("shots/{i}-identical/{tail}"))).collect();
        let rows = [7, 2, 7, 3].map(|i| {
            let path = format!("shots/{i}-identical//./{tail}/.").into();
            HistoryItem::new(path, ItemKind::Screenshot, FileMeta { len: i, modified: 1, created: 1 })
        });
        let hits =
            drain_indexed_primary(&rows, &mut selected, ExportProbe::Index).expect("distinct directory prefixes");
        let sizes: Vec<_> = hits
            .map(|(row, path, class)| {
                assert_eq!(class, classify(&row.path));
                assert_eq!(row.path, path);
                row.size_bytes
            })
            .collect();
        assert_eq!(sizes, [7, 2, 3]);
        assert!(selected.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn unusable_folder_window_leaves_selection_intact() {
    use crate::history::drain_indexed_primary;
    for tail in ["Shared/same.png", "Shared/Images/same.png"] {
        for suffix in ["", "-identical"] {
            let mut selected: HashSet<_> =
                (0..10).map(|i| PathBuf::from(format!("shots/{i}{suffix}/{tail}"))).collect();
            if !suffix.is_empty() {
                // The whole shortest component is a suffix of every other one.
                selected.insert(format!("shots/{suffix}/{tail}").into());
            }
            let original = selected.clone();
            assert!(drain_indexed_primary(&[], &mut selected, ExportProbe::Index).is_none());
            assert_eq!(selected, original);
        }
    }
}

#[cfg(unix)]
#[test]
fn export_probe_distinguishes_repeated_folders_from_colliding_tails() {
    let unique =
        |count| (0..count).map(|i| PathBuf::from(format!("shots/{i:04}-processed//Shared/./same.png/."))).collect();
    assert_eq!(export_probe(&unique(31)), ExportProbe::Scan);
    assert_eq!(export_probe(&unique(32)), ExportProbe::Index);
    // Different whole directory names with only three distinct eight-byte tails.
    let masked = (0..32).map(|i| PathBuf::from(format!("{i:04}-station-{:02}/same.png", i % 3))).collect();
    assert_eq!(export_probe(&masked), ExportProbe::Scan);
    let groups = (0..64).map(|i| PathBuf::from(format!("{i:04}/{:02}/Shared/same.png", i % 8))).collect();
    assert_eq!(export_probe(&groups), ExportProbe::Ancestor(2));
    let fixed = (0..64).map(|i| PathBuf::from(format!("{i:04}/Fixed/{:02}/same.png", i % 8))).collect();
    assert_eq!(export_probe(&fixed), ExportProbe::Scan);
}

#[cfg(unix)]
#[test]
fn half_selection_preserves_prefix_eligibility_spelling_and_ownership() {
    use std::os::unix::ffi::OsStrExt;
    let row = |path: &str, kind, len| HistoryItem::new(path.into(), kind, FileMeta { len, modified: len, created: 1 });
    let mut rows = vec![row("first.mov", ItemKind::Recording, 1), row("skip.png", ItemKind::Screenshot, 2)];
    let path = |i| PathBuf::from(format!("shots/{i:04}/Shared/same.png"));
    let mut selected: HashSet<_> = (0..32).map(path).collect();
    let storage = selected.get(&path(7)).unwrap().as_os_str().as_bytes().as_ptr();
    selected.insert("first.mov".into());
    // Leave request 31 stale. Index rows 30..0 twice with different metadata.
    // A matching but ineligible first row must also consume the request.
    for i in (0..31).rev() {
        let kind = if i == 8 { ItemKind::Recording } else { ItemKind::Screenshot };
        let sep = if i == 7 { "/" } else { "//./" };
        rows.push(row(&format!("shots/{i:04}{sep}Shared/same.png"), kind, 100 + i));
        rows.push(row(path(i).to_str().unwrap(), ItemKind::Screenshot, 200 + i));
    }
    let expected: Vec<_> = rows.iter().step_by(2).filter_map(ExportSource::from_item).collect();
    rows.resize(selected.len() * 2, rows[1].clone());
    assert_eq!(selected.len() * 2, rows.len());
    let actual = selected_sources(&rows, selected);
    assert_eq!(actual, expected);
    for (a, b) in actual.iter().zip(&expected) {
        assert_eq!(a.path().as_os_str(), b.path().as_os_str());
    }
    let exact = actual.iter().find(|source| source.path() == path(7)).unwrap();
    assert_eq!(exact.path().as_os_str().as_bytes().as_ptr(), storage);
}

#[cfg(unix)]
#[test]
fn repeated_directories_match_aliases_and_keep_first_rows_and_owned_paths() {
    use crate::history::drain_indexed_primary;
    use std::os::unix::ffi::OsStringExt;
    let path = |i: u64, alias| {
        let mut bytes = b"shots/".to_vec();
        bytes.push(0xff);
        let group = i % 12;
        if alias {
            bytes.extend(format!("{i:04}//{group:02}/./Shared//shot.PNG/.").bytes());
        } else {
            bytes.extend(format!("{i:04}/{group:02}/Shared/shot.PNG").bytes());
        }
        PathBuf::from(std::ffi::OsString::from_vec(bytes))
    };
    let row = |i, alias, kind, size| {
        HistoryItem::new(path(i, alias), kind, FileMeta { len: size, modified: size + 1, created: 1 })
    };
    let mut rows = vec![row(1, true, ItemKind::Recording, 701), row(2, true, ItemKind::Screenshot, 702)];
    rows.extend((0..128).rev().map(|i| row(i, false, ItemKind::Screenshot, i)));
    let selected: HashSet<_> = (0..129).map(|i| path(i, false)).collect();
    let probe = export_probe(&selected);
    assert_eq!(probe, ExportProbe::Ancestor(2));
    let mut indexed = selected.clone();
    let hits = drain_indexed_primary(&rows, &mut indexed, probe).expect("distinct ancestor keys");
    let sizes: Vec<_> = hits.map(|(item, ..)| item.size_bytes).collect();
    assert_eq!(sizes.len(), 128);
    assert_eq!(&sizes[..3], &[701, 702, 127]);
    assert!(!sizes.contains(&1) && !sizes.contains(&2));
    assert!(indexed.is_empty());

    // Keep the stale request, but put an unrelated row first so the
    // ineligible match is handled by the index, not the prefix scan.
    rows.insert(0, row(500, false, ItemKind::Screenshot, 500));
    let owned = selected.get(&path(127, false)).unwrap().as_os_str().as_encoded_bytes().as_ptr();
    let actual = selected_sources(&rows, selected);
    assert_eq!(actual.len(), 127);
    assert_eq!(actual[0].path.as_os_str(), rows[2].path.as_os_str());
    assert_eq!((actual[0].size, actual[0].modified), (702, 703));
    assert_eq!(actual[1].path.as_os_str().as_encoded_bytes().as_ptr(), owned);
    assert!(actual.iter().all(|s| s.size != 1 && s.size != 701 && s.size != 2));
}

#[cfg(unix)]
#[test]
fn variable_groups_use_the_parent_and_preserve_first_matches() {
    use crate::history::drain_indexed_primary;
    // Any 16 requests contain a repeated group and at least two widths.
    let path = |i: usize| format!("root/{i:04}/{:0width$}/shared/shot.PNG", 1, width = 1 + i % 8);
    let selected: HashSet<PathBuf> = (0..64).map(|i| path(i).into()).collect();
    let probe = export_probe(&selected);
    assert_eq!(probe, ExportProbe::VariableAncestor(2));
    let row =
        |path: &str, kind, len| HistoryItem::new(path.into(), kind, FileMeta { len, modified: len + 1, created: 1 });
    let mut rows = vec![
        row("root/0001/1/shared/shot.PNG", ItemKind::Screenshot, 700),
        row("root/0001//01/./shared/shot.PNG", ItemKind::Recording, 701),
        row("root/0000/1//shared/shot.PNG/.", ItemKind::Screenshot, 702),
    ];
    rows.extend((0..63).rev().map(|i| row(&path(i), ItemKind::Screenshot, i as u64)));
    let mut indexed = selected.clone();
    let hits = drain_indexed_primary(&rows, &mut indexed, probe).expect("distinct parent keys");
    let sizes: Vec<_> = hits
        .map(|(item, _, class)| {
            assert_eq!(class, Some(FileClass::Image));
            item.size_bytes
        })
        .collect();
    assert_eq!(sizes.len(), 63);
    assert_eq!(&sizes[..3], &[701, 702, 62]);
    assert!(indexed.is_empty());

    let actual = selected_sources(&rows, selected);
    assert_eq!(actual.len(), 62);
    assert_eq!(actual[0].path.as_os_str(), rows[2].path.as_os_str());
    assert_eq!((actual[0].size, actual[0].modified), (702, 703));
    assert!(actual.iter().skip(1).map(|s| s.size).eq((2..63).rev()));
}

#[cfg(unix)]
#[test]
fn variable_groups_reject_invalid_suffixes_and_restore_collisions() {
    use crate::history::drain_indexed_primary;
    let probe = ExportProbe::VariableAncestor(2);
    let paths = |parent: &str| -> HashSet<PathBuf> {
        (0..96)
            .map(|i| format!("root/{i:04}{parent}/{:0width$}/shared/file.png", 1, width = 1 + i % 3).into())
            .collect()
    };
    for extra in [
        "root/1234//shared/file.png",
        "root/1234/./shared/file.png",
        "root/1234/../shared/file.png",
        "root/1/00/shared/file.png",
        "root/1234//00/shared/file.png",
        "root/1234/00/other/file.png",
        "00/shared/file.png",
    ] {
        let mut selected = paths("");
        selected.insert(extra.into());
        let before = selected.clone();
        assert!(drain_indexed_primary(&[], &mut selected, probe).is_none(), "{extra}");
        assert_eq!(selected, before);
    }
    let mut selected = paths("/fixed");
    let before = selected.clone();
    assert!(drain_indexed_primary(&[], &mut selected, probe).is_none());
    assert_eq!(selected, before);
}

#[cfg(unix)]
#[test]
fn ancestor_probe_validates_unsampled_paths_and_restores_collisions() {
    use crate::history::drain_indexed_primary;
    let original: HashSet<PathBuf> =
        (0..96).map(|i| format!("root/{i:04}/{:03}/shared/file.png", i % 3).into()).collect();
    for extra in [
        "root/1234/00/shared/file.png",
        "root/1234/a/b/shared/file.png",
        "root/1234/003/other/file.png",
        "root/1234/003/shared/else.png",
        "root/1234/003/shared/file.png/.",
        "root/1/003/shared/file.png",
        "root/1234//003/shared/file.png",
    ] {
        let mut selected = original.clone();
        selected.insert(extra.into());
        let before = selected.clone();
        assert!(drain_indexed_primary(&[], &mut selected, ExportProbe::Ancestor(2)).is_none(), "{extra}");
        assert_eq!(selected, before);
    }
    // More than eight distinct paths have the same ancestor key.
    let mut crowded: HashSet<PathBuf> = (0..96).map(|i| format!("{i}/0012/{:03}/file.png", i % 3).into()).collect();
    let before = crowded.clone();
    assert!(drain_indexed_primary(&[], &mut crowded, ExportProbe::Ancestor(1)).is_none());
    assert_eq!(crowded, before);
}

#[cfg(unix)]
#[test]
fn crowded_half_selection_scans_all_requests_in_history_order() {
    let mut rows = Vec::new();
    for i in 0..128 {
        let path = format!("shots/{i:04}/{:02}/Shared/same.png", i % 4).into();
        rows.push(HistoryItem::new(path, ItemKind::Screenshot, FileMeta { len: i, modified: i, created: 1 }));
    }
    let selected = rows.iter().rev().step_by(2).map(|row| row.path.clone()).collect();
    let expected: Vec<_> = rows.iter().skip(1).step_by(2).filter_map(ExportSource::from_item).collect();
    assert_eq!(selected_sources(&rows, selected), expected);
}

#[cfg(unix)]
#[test]
fn dense_selection_keeps_the_first_row_across_raw_and_aliased_folders() {
    use std::os::unix::ffi::OsStringExt;
    let path = |i, suffix: &str| {
        let mut bytes = format!("shots/{i:03}").into_bytes();
        bytes.push(0xff);
        bytes.extend_from_slice(suffix.as_bytes());
        PathBuf::from(std::ffi::OsString::from_vec(bytes))
    };
    let exact = |i| path(i, "/A/Images/same.png");
    let row = |p, kind, len| HistoryItem::new(p, kind, FileMeta { len, modified: len, created: 1 });
    let selected: HashSet<_> = (0..81).map(exact).collect();
    let storage = selected.get(&exact(12)).unwrap().as_os_str().as_encoded_bytes().as_ptr();
    let mut rows = vec![row(exact(0), ItemKind::Screenshot, 0), row(exact(99), ItemKind::Screenshot, 1)];
    // Request 80 is stale. An ineligible first row consumes request 7.
    for i in (1..80).rev() {
        let p = if i == 12 { exact(i) } else { path(i, "//A/./Images//same.png/.") };
        let kind = if i == 7 { ItemKind::Recording } else { ItemKind::Screenshot };
        rows.push(row(p, kind, i));
    }
    rows.push(row(exact(7), ItemKind::Screenshot, 100));
    rows.push(row(exact(8), ItemKind::Screenshot, 101));
    let mut pending = selected.clone();
    let expected: Vec<_> =
        rows.iter().filter(|r| pending.remove(&r.path)).filter_map(ExportSource::from_item).collect();
    assert_eq!(expected.len(), 79);
    let actual = selected_sources(&rows, selected);
    assert_eq!(actual, expected);
    for (a, b) in actual.iter().zip(&expected) {
        assert_eq!(a.path().as_os_str(), b.path().as_os_str());
    }
    let moved = actual.iter().find(|s| s.path() == exact(12)).unwrap();
    assert_eq!(moved.path().as_os_str().as_encoded_bytes().as_ptr(), storage);
}

#[cfg(unix)]
#[test]
fn indexed_aliases_keep_distinct_prefixes_and_the_first_eligible_decision() {
    use crate::history::drain_indexed_primary;
    let request = |i| PathBuf::from(format!("shots/a/../{i:04}/same.PNG/."));
    let mut selected: HashSet<_> = (0..72).map(request).collect();
    let mut rows = Vec::new();
    for i in (0..71).rev() {
        let row = |p, kind, n| HistoryItem::new(p, kind, FileMeta { len: i, modified: n, created: 1 });
        // All these rows share the same key. Neither "." at the start
        // nor a missing ".." can be ignored. Request 71 is stale.
        for prefix in ["./shots/a/..", "/shots/a/..", "shots/a", "shots"] {
            rows.push(row(format!("{prefix}/{i:04}/same.PNG").into(), ItemKind::Screenshot, 0));
        }
        let kind = if i == 7 { ItemKind::Recording } else { ItemKind::Screenshot };
        rows.push(row(format!("shots//a//../{i:04}/./same.PNG//").into(), kind, 1));
        rows.push(row(request(i), ItemKind::Screenshot, 2));
    }
    let mut pending = selected.clone();
    let expected: Vec<_> =
        rows.iter().filter(|r| pending.remove(&r.path)).filter_map(ExportSource::from_item).collect();
    assert_eq!(expected.len(), 70);
    let actual = selected_sources(&rows, selected.clone());
    assert_eq!(actual, expected);
    for (a, b) in actual.iter().zip(&expected) {
        assert_eq!(a.path().as_os_str(), b.path().as_os_str());
    }
    let hits = drain_indexed_primary(&rows, &mut selected, ExportProbe::Index).expect("unique four-byte folder keys");
    let times: Vec<_> = hits.map(|(row, ..)| row.modified_at).collect();
    assert_eq!(times, vec![1; 71]);
}

#[cfg(unix)]
#[test]
fn crowded_folders_require_a_literal_filename_before_sharing_classification() {
    let paths = |a: &str, b: &str| [PathBuf::from(a), PathBuf::from(b)].into_iter().collect();
    assert_eq!(common_file_class(&paths("a/shot.PNG", "b//shot.PNG")), Some(FileClass::Image));
    for (a, b) in [
        ("a/shot.png", "b/.shot.png"),
        ("a/shot.png/.", "b/clip.mov/."),
        ("a/shot.png/", "b/clip.mov/"),
        ("a/shot.png", "b/shot.PNG"),
        ("a/shot.png", "shot.png"),
    ] {
        assert_eq!(common_file_class(&paths(a, b)), None);
    }
    let mut rows = Vec::new();
    for i in 0..128 {
        let file = if i == 98 { ".shot.png" } else { "shot.png" };
        let path = format!("shots/{i:04}/{:02}/{file}", i % 4).into();
        rows.push(HistoryItem::new(path, ItemKind::Screenshot, FileMeta { len: i, modified: 2, created: 1 }));
    }
    let selected = rows.iter().map(|row| row.path.clone()).collect();
    let expected: Vec<_> = rows.iter().filter_map(ExportSource::from_item).collect();
    assert_eq!(expected.len(), 127);
    assert_eq!(selected_sources(&rows, selected), expected);
}

#[cfg(unix)]
#[test]
fn full_selection_keeps_first_matches_even_when_requests_are_stale() {
    let path = |i| PathBuf::from(format!("shots/{i:04}/shared/clip.MOV"));
    let row = |i, kind, len| HistoryItem::new(path(i), kind, FileMeta { len, modified: len, created: 1 });
    for count in [64, 65, 66, 128] {
        let selected: HashSet<_> = (0..count).map(path).collect();
        let mut rows: Vec<_> = (0..count - 2).rev().map(|i| row(i, ItemKind::Recording, i)).collect();
        rows[3].kind = ItemKind::Screenshot;
        rows[4].path.push(".");
        rows.push(row(count - 6, ItemKind::Recording, 900));
        rows.push(row(count - 7, ItemKind::Recording, 901));
        assert_eq!(rows.len(), selected.len());
        let expected: Vec<_> = rows[..rows.len() - 2].iter().filter_map(ExportSource::from_item).collect();
        let actual = selected_sources(&rows, selected);
        assert_eq!(actual, expected);
        assert_eq!(actual[3].path().as_os_str(), rows[4].path.as_os_str());
    }
}

#[cfg(unix)]
#[test]
fn folder_classification_rejects_hidden_files_and_checks_mixed_names_individually() {
    for (name, last) in [(".hidden.png", ".hidden.png"), ("shot.png", "shot.mov"), ("clip.mov", "shot.png")] {
        let mut rows = Vec::new();
        for i in 0..128 {
            let file = if i == 127 { last } else { name };
            let path = format!("shots/{i:04}/shared/{file}").into();
            rows.push(HistoryItem::new(path, ItemKind::Screenshot, FileMeta { len: i, modified: 2, created: 1 }));
        }
        let selected = rows.iter().map(|row| row.path.clone()).collect();
        let expected: Vec<_> = rows.iter().filter_map(ExportSource::from_item).collect();
        assert_eq!(selected_sources(&rows, selected), expected);
    }
}

#[test]
fn fifo_one_worker_at_a_time_across_folders_and_window_lifetimes() {
    let d = Scratch::new();
    let a = d.source("a.png", b"one");
    let b = d.source("b.m4v", b"two");
    let mut q = ExportQueue::default();
    q.enqueue(d.out(), vec![a]);
    let batch = q.start_next().unwrap();
    q.enqueue(d.0.clone(), vec![b]);
    assert!(q.start_next().is_none());
    assert_eq!(q.progress(), (0, 2));
    let result = batch.run(|| assert_eq!(q.progress(), (1, 2)));
    assert!(q.start_next().is_none());
    q.finish(result);
    assert_eq!(q.saved(), 1);
    assert_eq!(fs::read(d.out().join("a.png")).unwrap(), b"one");
    drain(&mut q);
    assert_eq!(q.saved(), 2);
    assert_eq!(q.last_output(), Some(d.0.join("b (2).m4v").as_path()));
    assert_eq!(fs::read(q.last_output().unwrap()).unwrap(), b"two");
}

#[test]
fn reuses_copy_workspace_but_resets_name_cache_for_a_new_folder() {
    let d = Scratch::new();
    let first = d.source("first/Screenshot.png", b"one");
    let second = d.source("second/Screenshot.png", b"two");
    let third = d.source("third/Screenshot.png", b"three");
    let mut q = ExportQueue::default();
    q.enqueue(d.out(), vec![first]);
    q.enqueue(d.out(), vec![second]);
    q.enqueue(d.0.clone(), vec![third]);
    drain(&mut q);
    assert_eq!(fs::read(d.out().join("Screenshot.png")).unwrap(), b"one");
    assert_eq!(fs::read(d.out().join("Screenshot (2).png")).unwrap(), b"two");
    assert_eq!(fs::read(d.0.join("Screenshot.png")).unwrap(), b"three");
}

#[test]
fn no_clobber_even_for_repeated_unicode_names_and_gaps() {
    let d = Scratch::new();
    fs::write(d.out().join("图.png"), b"old").unwrap();
    fs::write(d.out().join("图 (3).png"), b"keep").unwrap();
    let mut q = ExportQueue::default();
    let sources = (0..6).map(|i| d.source(&format!("{i}/图.png"), &[i])).collect();
    q.enqueue(d.out(), sources);
    drain(&mut q);
    assert_eq!(q.saved(), 6);
    assert_eq!(fs::read(d.out().join("图.png")).unwrap(), b"old");
    assert_eq!(fs::read(d.out().join("图 (3).png")).unwrap(), b"keep");
    for (i, n) in [2, 4, 5, 6, 7, 8].into_iter().enumerate() {
        let dest = d.out().join(format!("图 ({n}).png"));
        assert_eq!(fs::read(&dest).unwrap(), [i as u8]);
        fs::write(dest, b"independent").unwrap();
        assert_eq!(fs::read(d.0.join(format!("{i}/图.png"))).unwrap(), [i as u8]);
    }
    assert_eq!(d.outputs(), 9);
    let manifest = d.manifest();
    assert_eq!(manifest.as_array().unwrap().len(), 6);
    for (row, n) in manifest.as_array().unwrap().iter().zip([2, 4, 5, 6, 7, 8]) {
        assert_eq!(row["file_name"], format!("图 ({n}).png"));
    }
}

#[test]
fn max_length_ascii_collisions_resize_the_stem_at_ten_and_log_actual_names() {
    let d = Scratch::new();
    let name = format!("{}.PNG", "a".repeat(251));
    let mut q = ExportQueue::default();
    q.enqueue(d.out(), (1..=11).map(|i| d.source(&format!("{i}/{name}"), &[i])).collect());
    drain(&mut q);
    assert_eq!(q.saved(), 11);
    let rows = d.manifest();
    for i in 1..=11 {
        let expected = match i {
            1 => name.clone(),
            2..=9 => format!("{} ({i}).PNG", "a".repeat(247)),
            _ => format!("{} ({i}).PNG", "a".repeat(246)),
        };
        assert_eq!(expected.len(), 255);
        assert_eq!(rows[i - 1]["file_name"], expected);
        assert_eq!(fs::read(d.out().join(expected)).unwrap(), [i as u8]);
    }
    assert_eq!(d.outputs(), 12);
}

#[test]
fn max_length_unicode_collisions_keep_whole_characters_and_skip_occupied_names() {
    let d = Scratch::new();
    let prefix = "图".repeat(82);
    let name = format!("{prefix}📷x.png");
    assert_eq!(name.len(), 255);
    fs::write(d.out().join(&name), b"original").unwrap();
    fs::write(d.out().join(format!("{prefix} (2).png")), b"keep").unwrap();
    let mut q = ExportQueue::default();
    q.enqueue(d.out(), vec![d.source(&name, b"new")]);
    drain(&mut q);
    assert_eq!(q.saved(), 1);
    let actual = format!("{prefix} (3).png");
    assert_eq!(d.manifest()[0]["file_name"], actual);
    assert_eq!(fs::read(d.out().join(actual)).unwrap(), b"new");
    assert_eq!(fs::read(d.out().join(name)).unwrap(), b"original");
    assert_eq!(fs::read(d.out().join(format!("{prefix} (2).png"))).unwrap(), b"keep");
    assert_eq!(d.outputs(), 4);
}

#[test]
fn distinct_names_that_shorten_to_the_same_stem_never_overwrite_each_other() {
    let d = Scratch::new();
    let prefix = "a".repeat(247);
    let one = format!("{prefix}0001.png");
    let two = format!("{prefix}0002.png");
    fs::write(d.out().join(&one), b"old-one").unwrap();
    fs::write(d.out().join(&two), b"old-two").unwrap();
    let mut q = ExportQueue::default();
    q.enqueue(d.out(), vec![d.source(&one, b"first"), d.source(&two, b"second")]);
    drain(&mut q);
    assert_eq!(q.saved(), 2);
    let rows = d.manifest();
    for (i, bytes) in [b"first".as_slice(), b"second"].into_iter().enumerate() {
        let name = format!("{prefix} ({}).png", i + 2);
        assert_eq!(rows[i]["file_name"], name);
        assert_eq!(fs::read(d.out().join(name)).unwrap(), bytes);
    }
    assert_eq!(fs::read(d.out().join(one)).unwrap(), b"old-one");
    assert_eq!(fs::read(d.out().join(two)).unwrap(), b"old-two");
}

#[test]
fn cancel_stops_active_and_queued_work_but_preserves_later_additions() {
    let d = Scratch::new();
    let a = d.source("a.mp4", b"done");
    let b = d.source("b.png", b"cancel");
    let c = d.source("c.png", b"new");
    let mut q = ExportQueue::default();
    q.enqueue(d.out(), vec![a, b.clone()]);
    q.enqueue(d.out(), vec![b]);
    let batch = q.start_next().unwrap();
    let result = batch.run(|| {
        q.cancel_remaining();
        q.cancel_remaining();
        q.enqueue(d.out(), vec![c.clone()]);
        assert!(q.start_next().is_none());
    });
    q.finish(result);
    drain(&mut q);
    assert_eq!(q.progress(), (4, 4));
    assert_eq!(q.saved(), 2);
    assert_eq!(q.cancelled(), 2);
    assert!(!d.out().join("b.png").exists());
    assert_eq!(d.outputs(), 3);
    assert_eq!(
        q.manifests(),
        &[ManifestOutcome::Cancelled, ManifestOutcome::Saved(d.out().join("Lumora Export.json"))]
    );
    assert_eq!(d.manifest().as_array().unwrap().len(), 1);
    assert_eq!(d.manifest()[0]["file_name"], "c.png");
}

#[test]
fn cancelled_in_the_middle_of_a_large_copy_removes_staging_file() {
    let d = Scratch::new();
    let src = d.source("a.mov", &vec![5; 1024 * 1024 + 17]);
    let mut copier = copy::Copier::new(d.out());
    let mut checks = 0;
    let path = copier
        .publish(&src, || {
            checks += 1;
            assert!(!d.out().join("a.mov").exists());
            checks == 3
        })
        .unwrap();
    assert!(path.is_none());
    assert_eq!(d.outputs(), 0);
    let path = copier.publish(&src, || false).unwrap().unwrap();
    assert_eq!(fs::read(path).unwrap(), fs::read(src.path()).unwrap());
}

#[test]
fn missing_changed_and_empty_sources_fail_individually() {
    let d = Scratch::new();
    let missing = d.source("a.png", b"one");
    let changed = d.source("b.png", b"two");
    let empty = d.source("c.mov", b"");
    let good = d.source("d.mp4", b"ok");
    let mut q = ExportQueue::default();
    q.enqueue(d.out(), vec![missing.clone(), changed.clone(), empty.clone(), good]);
    fs::remove_file(missing.path()).unwrap();
    fs::write(changed.path(), b"longer").unwrap();
    drain(&mut q);
    assert_eq!(q.failed(), [missing, changed, empty].map(|s| (s, ExportFailure::Source)));
    assert_eq!(q.saved(), 1);
    assert_eq!(d.outputs(), 2);
    assert_eq!(d.manifest().as_array().unwrap().len(), 1);
    assert_eq!(d.manifest()[0]["file_name"], "d.mp4");
}

#[test]
fn changed_during_copy_is_not_published() {
    let d = Scratch::new();
    let a = d.source("a.png", b"before");
    let mut copier = copy::Copier::new(d.out());
    let mut n = 0;
    let result = copier.publish(&a, || {
        n += 1;
        if n == 3 {
            fs::write(a.path(), b"after edit").unwrap();
        }
        false
    });
    assert!(result.is_err());
    assert_eq!(d.outputs(), 0);
}

#[test]
fn failed_only_retry_uses_a_new_destination_and_resets_counts() {
    let d = Scratch::new();
    let a = d.source("a.png", b"a");
    let b = d.source("b.mov", b"b");
    let mut q = ExportQueue::default();
    q.enqueue(d.out(), vec![a]);
    q.enqueue(d.0.join("not-a-folder"), vec![b.clone()]);
    drain(&mut q);
    q.enqueue(d.out(), vec![]);
    assert_eq!(q.progress(), (2, 2));
    assert_eq!(q.failed(), &[(b, ExportFailure::Destination)]);
    q.enqueue(d.out(), q.failed().iter().map(|(s, _)| s.clone()).collect());
    drain(&mut q);
    assert!(q.failed().is_empty());
    assert_eq!(q.saved(), 1);
    assert_eq!(d.outputs(), 4);
    assert_eq!(q.manifests(), &[ManifestOutcome::Saved(d.out().join("Lumora Export (2).json"))]);
    assert_eq!(d.manifest()[0]["file_name"], "a.png");
}

#[cfg(unix)]
#[test]
fn symlinks_are_neither_followed_nor_overwritten() {
    use std::os::unix::fs::symlink;
    let d = Scratch::new();
    let a = d.source("a.png", b"abc");
    let b = d.source("b.png", b"def");
    fs::remove_file(a.path()).unwrap();
    symlink(b.path(), a.path()).unwrap();
    symlink(d.out().join("absent"), d.out().join("b.png")).unwrap();
    let mut q = ExportQueue::default();
    q.enqueue(d.out(), vec![a.clone(), b]);
    drain(&mut q);
    assert_eq!(q.failed(), &[(a, ExportFailure::Source)]);
    assert!(d.out().join("b.png").is_symlink());
    assert_eq!(fs::read(d.out().join("b (2).png")).unwrap(), b"def");
    assert_eq!(d.outputs(), 3);
    assert_eq!(d.manifest()[0]["file_name"], "b (2).png");
}

#[cfg(unix)]
#[test]
fn replacing_source_during_copy_does_not_export_a_stale_revision() {
    let d = Scratch::new();
    let a = d.source("a.png", b"original");
    let b = d.source("b.png", b"replaced");
    let mut copier = copy::Copier::new(d.out());
    let mut n = 0;
    let result = copier.publish(&a, || {
        n += 1;
        if n == 3 {
            fs::rename(b.path(), a.path()).unwrap();
        }
        false
    });
    assert_eq!(result, Err(ExportFailure::Source));
    assert_eq!(d.outputs(), 0);
}

#[test]
fn cancelling_before_dispatch_and_late_result_cannot_release_another_worker() {
    let d = Scratch::new();
    let a = d.source("a.png", b"one");
    let mut q = ExportQueue::default();
    q.enqueue(d.out(), vec![a.clone()]);
    q.cancel_remaining();
    assert_eq!(q.cancelled(), 1);
    assert!(q.start_next().is_none());
    assert!(q.manifests().is_empty());
    assert_eq!(d.outputs(), 0);
    q.enqueue(d.out(), vec![a.clone()]);
    let mut other = ExportQueue::default();
    other.enqueue(d.out(), vec![a]);
    let batch = q.start_next().unwrap();
    let foreign = other.start_next().unwrap();
    other.cancel_remaining();
    q.finish(foreign.run(|| unreachable!()));
    assert!(!q.is_idle());
    assert_eq!(q.progress(), (0, 1));
    q.finish(batch.run(|| {}));
    assert_eq!(q.saved(), 1);
    assert_eq!(q.cancelled(), 0);
}

#[test]
fn multi_select_snapshots_only_successful_rows_with_their_actual_names() {
    let d = Scratch::new();
    let capture = |name: &str, data: &[u8], created| {
        let path = d.source(name, data).path;
        let mut meta = FileMeta::of(&path).unwrap();
        meta.created = created;
        HistoryItem::new(path, ItemKind::Screenshot, meta)
    };
    let mut first = capture("a/截图.png", b"one", 1_700_000_003);
    first.tags.extend(["项目 A".into(), "a,\"b".into()]);
    first.ocr_text = Some("识别\n\"quoted\"\\end\t🖋".into());
    first.document = Some(d.0.join("private.lumora"));
    let mut missing = capture("gone.png", b"missing", 1_700_000_002);
    missing.ocr_text = Some("absent from manifest".into());
    fs::remove_file(&missing.path).unwrap();
    let last = capture("b/截图.png", b"two", 1_700_000_001);
    let ignored = capture("skip.png", b"skip", 1_700_000_000);
    let items = Rc::new(vec![first, missing, last, ignored]);
    let mut search = HistorySearch::new(items.clone(), Filter::All, "");
    for index in [2, 0, 1, 0] {
        search.set_selected(index, true);
    }
    let sources = selected_sources(&items, search.selected().clone());
    assert_eq!(sources.len(), 3);
    assert!(!format!("{sources:?}").contains("quoted"));
    drop(search);
    drop(items);

    fs::write(d.out().join("Lumora Export.json"), b"previous").unwrap();
    fs::write(d.out().join("截图.png"), b"untouched").unwrap();
    let mut queue = ExportQueue::default();
    queue.enqueue(d.out(), sources);
    let batch = queue.start_next().unwrap();
    let manifest = d.out().join("Lumora Export (2).json");
    queue.finish(batch.run(|| assert!(!manifest.exists())));
    assert_eq!(queue.progress(), (3, 3));
    assert_eq!(queue.saved(), 2);
    assert_eq!(queue.failed().len(), 1);
    assert_eq!(queue.failed()[0].0.path(), d.0.join("gone.png"));
    assert_eq!(queue.failed()[0].1, ExportFailure::Source);
    assert_eq!(queue.manifests(), &[ManifestOutcome::Saved(manifest.clone())]);
    assert_eq!(d.outputs(), 5);
    assert_eq!(fs::read(d.out().join("截图.png")).unwrap(), b"untouched");
    assert_eq!(fs::read(d.out().join("截图 (2).png")).unwrap(), b"one");
    assert_eq!(fs::read(d.out().join("截图 (3).png")).unwrap(), b"two");
    assert_eq!(fs::read(d.out().join("Lumora Export.json")).unwrap(), b"previous");
    let rows: Value = serde_json::from_slice(&fs::read(manifest).unwrap()).unwrap();
    assert_eq!(
        rows,
        json!([
            {"file_name":"截图 (2).png", "created_at":1700000003, "tags":["a,\"b", "项目 A"], "ocr_text":"识别\n\"quoted\"\\end\t🖋"},
            {"file_name":"截图 (3).png", "created_at":1700000001, "tags":[], "ocr_text":null}
        ])
    );
}

#[test]
fn filtered_select_all_exports_matches_beyond_the_first_page() {
    let d = Scratch::new();
    let mut items = Vec::new();
    for i in 0..124 {
        let path = d.source(&format!("item-{i}.png"), &[i]).path;
        let meta = FileMeta::of(&path).unwrap();
        let mut item = HistoryItem::new(path, ItemKind::Screenshot, meta);
        item.ocr_text = Some(if i == 1 { "excluded" } else { "needle" }.into());
        if i != 2 {
            item.tags.insert("keep".into());
        }
        item.favorite = i != 3;
        items.push(item);
    }
    let items = Rc::new(items);
    let mut search = HistorySearch::new(items.clone(), Filter::Screenshots, "needle");
    search.set_text_only(true);
    search.set_favorites_only(true);
    search.set_tag_filter(Some("keep"));
    search.set_all_selected(true);
    assert_eq!(search.selected().len(), 121);
    let mut queue = ExportQueue::default();
    queue.enqueue(d.out(), selected_sources(&items, search.selected().clone()));
    drain(&mut queue);
    assert_eq!(queue.saved(), 121);
    assert_eq!(d.outputs(), 122);
    let rows = d.manifest();
    assert_eq!(rows.as_array().unwrap().len(), 121);
    for (index, i) in std::iter::once(0).chain(4..124).enumerate() {
        let name = format!("item-{i}.png");
        assert_eq!(rows[index]["file_name"], name);
        assert_eq!(fs::read(d.out().join(name)).unwrap(), [i as u8]);
    }
}

#[test]
fn cancel_after_last_copy_leaves_completed_media_but_no_manifest() {
    let d = Scratch::new();
    let mut q = ExportQueue::default();
    q.enqueue(d.out(), vec![d.source("last.png", b"ok")]);
    let batch = q.start_next().unwrap();
    let result = batch.run(|| q.cancel_remaining());
    q.finish(result);
    assert_eq!(q.manifests(), &[ManifestOutcome::Cancelled]);
    assert_eq!(q.progress(), (1, 1));
    assert_eq!(q.saved(), 1);
    assert_eq!(fs::read(d.out().join("last.png")).unwrap(), b"ok");
    assert_eq!(d.outputs(), 1);
}

#[test]
fn cancelling_while_serializing_or_before_link_removes_private_manifest() {
    let d = Scratch::new();
    let mut copier = copy::Copier::new(d.out());
    let rows: Vec<_> = (0..2)
        .map(|i| ManifestEntry {
            file_name: format!("{i}.png"),
            created_at: i,
            tags: Vec::new(),
            ocr_text: Some("x".repeat(20_000)),
        })
        .collect();
    for stop in [3, 4] {
        let mut checks = 0;
        let outcome = copier.publish_manifest(&rows, || {
            checks += 1;
            assert!(!d.out().join("Lumora Export.json").exists());
            checks == stop
        });
        assert_eq!(outcome, ManifestOutcome::Cancelled);
        assert_eq!(d.outputs(), 0);
    }
}

#[test]
fn failed_manifest_is_reported_separately_and_does_not_retry_saved_media() {
    let d = Scratch::new();
    let moved = d.0.join("moved");
    let mut q = ExportQueue::default();
    q.enqueue(d.out(), vec![d.source("ok.png", b"ok")]);
    let batch = q.start_next().unwrap();
    q.finish(batch.run(|| fs::rename(d.out(), &moved).unwrap()));
    assert_eq!(q.manifests(), &[ManifestOutcome::Failed(d.out())]);
    assert_eq!(q.saved(), 1);
    assert!(q.failed().is_empty());
    assert_eq!(q.progress(), (1, 1));
    assert_eq!(fs::read(moved.join("ok.png")).unwrap(), b"ok");
    assert_eq!(fs::read_dir(moved).unwrap().count(), 1);
}

#[test]
fn no_success_produces_no_empty_manifest_and_retry_preserves_metadata() {
    let d = Scratch::new();
    let mut src = d.source("retry.png", b"queued");
    src.ocr_text = Some(String::new());
    src.tags.push("saved tag".into());
    let mut q = ExportQueue::default();
    q.enqueue(d.0.join("absent"), vec![src]);
    drain(&mut q);
    assert!(q.manifests().is_empty());
    assert_eq!(q.failed()[0].1, ExportFailure::Destination);
    q.enqueue(d.out(), vec![q.failed()[0].0.clone()]);
    drain(&mut q);
    assert_eq!(d.manifest()[0]["ocr_text"], "");
    assert_eq!(d.manifest()[0]["tags"], json!(["saved tag"]));
}
