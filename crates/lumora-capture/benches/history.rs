//! cargo bench --locked -j 1 -p lumora-capture --bench history
//! Append `-- --baseline` to replay the e993fb0 window and document paths.
//! Preparation and verification are outside each timed interval.

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use lumora_core::annotate::Document;
use lumora_core::history::{matching_items, FileMeta, Filter, HistoryItem, HistorySearch, ItemKind};
use lumora_core::lumora_doc::{self, ImageInfo, LumoraDoc};

const PAGE: usize = 120;
const QUERY: &str = "lumora 截图 NEEDLE";

fn measure<I, O>(name: &str, prepare: impl Fn() -> I, run: impl Fn(I) -> O, check: impl Fn(O)) {
    let bench = std::env::args().any(|arg| arg == "--bench");
    let (warmup, samples) = if bench { (3, 41) } else { (0, 1) };
    let mut times = Vec::with_capacity(samples);
    for i in 0..warmup + samples {
        let input = black_box(prepare());
        let start = Instant::now();
        let result = black_box(run(input));
        let elapsed = start.elapsed();
        check(result);
        if i >= warmup {
            times.push(elapsed.as_secs_f64() * 1_000.0);
        }
    }
    times.sort_by(f64::total_cmp);
    let p95 = times[(samples * 95).div_ceil(100) - 1];
    println!("{name}\t{samples}\t{:.6}\t{p95:.6}", times[samples / 2]);
}

// Mirror the old State::visible including the clone. Keep page planning
// identical on both paths and verify every displayed thumbnail key.
fn old_visible(items: &[HistoryItem], query: &str) -> Vec<HistoryItem> {
    matching_items(items, Filter::All, query).cloned().collect()
}

type Page = (usize, Vec<String>);
fn page<'a>(items: impl ExactSizeIterator<Item = &'a HistoryItem>, limit: usize) -> Page {
    (items.len(), items.take(limit).map(HistoryItem::thumb_key).collect())
}

fn window(baseline: bool) {
    let items: Rc<Vec<_>> = Rc::new(
        (0..5_000)
            .map(|i| {
                let meta = FileMeta { len: 1024, modified: i, created: i };
                let mut item = HistoryItem::new(format!("Lumora-{i}.png").into(), ItemKind::Screenshot, meta);
                let mut text = "Screenshot 截图 擷取畫面 ".repeat(16);
                if i % 20 == 0 {
                    text.push_str("Needle");
                }
                item.ocr_text = Some(text);
                item
            })
            .collect(),
    );
    let first = page(items.iter(), PAGE);
    let found = page(items.iter().step_by(20), PAGE);
    let more = page(items.iter().step_by(20), PAGE * 2);
    measure(
        "history_open",
        || &items,
        |snapshot| {
            if baseline {
                let copy = snapshot.as_ref().clone();
                (page(old_visible(&copy, "").iter(), PAGE), Some(copy), None)
            } else {
                let mut search = HistorySearch::default();
                search.replace_items(snapshot.clone(), PAGE);
                let first = page(search.iter(), PAGE);
                (first, None, Some(search))
            }
        },
        |(p, _, _)| assert_eq!(p, first),
    );
    let typing = ["lumora 截图 N", "lumora 截图 NE", "lumora 截图 NEE", "lumora 截图 NEED", "lumora 截图 NEEDL", QUERY];
    // "N" also matches the .png extension. Only "NE" and longer restrict
    // the result to the 250 captures containing Needle.
    for (metric, queries, limit) in [
        ("history_cold", &[QUERY][..], PAGE),
        ("history_typing", &typing[..], PAGE),
        ("history_more", &[QUERY][..], PAGE * 2),
    ] {
        let paging = limit > PAGE;
        measure(
            metric,
            || (!baseline).then(|| HistorySearch::new(items.clone(), Filter::All, if paging { QUERY } else { "" })),
            |mut search| {
                let mut pages = Vec::with_capacity(queries.len());
                for &query in queries {
                    if let Some(s) = &mut search {
                        if !paging {
                            s.set_query(black_box(query));
                        }
                        pages.push(page(s.iter(), limit));
                    } else {
                        pages.push(page(old_visible(&items, black_box(query)).iter(), limit));
                    }
                }
                // Keep the window's current search alive through the sample.
                (pages, search)
            },
            |(pages, _)| {
                assert_eq!(pages.len(), queries.len());
                for (p, &query) in pages.iter().zip(queries) {
                    let expected = if paging {
                        &more
                    } else if query == typing[0] {
                        &first
                    } else {
                        &found
                    };
                    assert_eq!(p.0, expected.0, "{query}");
                    assert!(p.1 == expected.1, "thumbnail order for {query}");
                }
            },
        );
    }
}

struct Fixture(PathBuf);

impl Fixture {
    fn new(png: Vec<u8>) -> Self {
        let image = ImageInfo { width_px: 1600, height_px: 900, scale: 2.0 };
        let doc = LumoraDoc::from_editor_state(&Document::new(image.size_points()), png, image, None, 0);
        let prefix = std::env::temp_dir().join("lumora-history");
        loop {
            let dir = lumora_doc::temp_path_for(&prefix);
            match std::fs::create_dir(&dir) {
                Ok(()) => {
                    let fixture = Self(dir.join("shot.lumora"));
                    std::fs::write(&fixture.0, doc.encode()).unwrap();
                    lumora_doc::with_png(&fixture.0, |bytes| assert_eq!(bytes, doc.png)).unwrap();
                    return fixture;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_dir(self.0.parent().unwrap());
    }
}

fn thumbnail<T>(path: &Path, baseline: bool, decode: impl FnOnce(&[u8]) -> T) -> T {
    if baseline {
        let doc = lumora_doc::read(path).unwrap();
        decode(&doc.png)
    } else {
        lumora_doc::with_png(path, decode).unwrap()
    }
}

fn document(baseline: bool) {
    // Synthetic payload with PNG signature. This measures file read and
    // validated container access only. The native case below uses real pixels.
    const SIZE: usize = 4 * 1024 * 1024;
    let mut buf = vec![42; SIZE];
    buf[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
    let file = Fixture::new(buf);
    measure(
        "history_thumb_payload",
        || &file.0,
        |p| thumbnail(p, baseline, |bytes| (black_box(bytes).len(), bytes[SIZE - 1])),
        |summary| assert_eq!(summary, (SIZE, 42)),
    );
    #[cfg(target_os = "macos")]
    {
        use lumora_capture::image;
        use lumora_core::history::THUMB_MAX_PX;
        let cover = image::decode_image(include_bytes!("../../../assets/readme/cover-en.jpg")).unwrap();
        let file = Fixture::new(image::png_bytes(&cover, 2.0).unwrap());
        measure(
            "history_thumb_imageio",
            || &file.0,
            |p| thumbnail(p, baseline, |bytes| image::thumbnail_data(bytes, THUMB_MAX_PX).unwrap()),
            |img| assert_eq!(image::pixel_size(&img), (480, 270)),
        );
    }
}

fn main() {
    let baseline = std::env::args().any(|arg| arg == "--baseline");
    println!("metric\tsamples\tp50_ms\tp95_ms");
    window(baseline);
    document(baseline);
}
