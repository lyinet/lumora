//! Smart redaction (智能打码): find personal and secret data in a capture.
//!
//! Local-first. Text detectors run over the on-device OCR result (boxes
//! from Vision): emails, phone numbers, Chinese ID cards, bank cards, API
//! keys and tokens, IPv4 addresses and secrets in URL queries. Face boxes
//! come from Vision on macOS. An optional AI pass (off by default) sends
//! only the recognised text lines — never the image — to the configured
//! model. Every hit becomes a rectangle for a redaction annotation.

pub mod ai;
pub mod detect;
pub mod layout;

use serde::{Deserialize, Serialize};

use crate::annotate::{Document, RedactMode, Shape};
use crate::geometry::Rect;
use crate::ocr::TextBox;

pub use detect::{detect, Hit};
pub use layout::{ocr_lines, OcrLine};

/// What a redaction hides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Email,
    Phone,
    IdCard,
    BankCard,
    Secret,
    IpAddress,
    UrlToken,
    Face,
    /// Flagged by the AI pass without a known category.
    Other,
}

impl Category {
    /// The categories with a Settings checkbox (faces have their own).
    pub const TEXT: [Category; 7] = [
        Category::Email,
        Category::Phone,
        Category::IdCard,
        Category::BankCard,
        Category::Secret,
        Category::IpAddress,
        Category::UrlToken,
    ];
}

/// `[redact]` section of `settings.toml`. Every field has a default, so
/// files from before v0.5 load unchanged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RedactSettings {
    pub email: bool,
    pub phone: bool,
    pub id_card: bool,
    pub bank_card: bool,
    pub secret: bool,
    pub ip_address: bool,
    pub url_token: bool,
    /// Detect faces (Vision, on device).
    pub faces: bool,
    /// How detected areas are hidden.
    pub mode: RedactMode,
    /// Also ask the AI model which text lines are sensitive (text only).
    /// Needs AI writing to be enabled; off by default.
    pub ai_check: bool,
    /// Redact every new screenshot before it is copied or saved (local
    /// detectors only). Off by default.
    pub auto_redact: bool,
}

impl Default for RedactSettings {
    fn default() -> Self {
        RedactSettings {
            email: true,
            phone: true,
            id_card: true,
            bank_card: true,
            secret: true,
            ip_address: true,
            url_token: true,
            faces: true,
            mode: RedactMode::Pixelate,
            ai_check: false,
            auto_redact: false,
        }
    }
}

impl RedactSettings {
    pub fn detects_text(&self) -> bool {
        Category::TEXT.iter().any(|&c| self.enabled(c))
    }

    pub fn enabled(&self, c: Category) -> bool {
        match c {
            Category::Email => self.email,
            Category::Phone => self.phone,
            Category::IdCard => self.id_card,
            Category::BankCard => self.bank_card,
            Category::Secret => self.secret,
            Category::IpAddress => self.ip_address,
            Category::UrlToken => self.url_token,
            Category::Face => self.faces,
            Category::Other => true,
        }
    }

    pub fn set(&mut self, c: Category, on: bool) {
        let slot = match c {
            Category::Email => &mut self.email,
            Category::Phone => &mut self.phone,
            Category::IdCard => &mut self.id_card,
            Category::BankCard => &mut self.bank_card,
            Category::Secret => &mut self.secret,
            Category::IpAddress => &mut self.ip_address,
            Category::UrlToken => &mut self.url_token,
            Category::Face => &mut self.faces,
            Category::Other => return,
        };
        *slot = on;
    }
}

/// One thing to hide. `rects` are in the OCR boxes' space (one per box the
/// match touched).
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub category: Category,
    pub rects: Vec<Rect>,
}

/// Padding around text matches, as a fraction of the line height.
pub const TEXT_PAD: f64 = 0.15;

/// Run the enabled text detectors over OCR `boxes`.
pub fn find_in_text(boxes: &[TextBox], settings: &RedactSettings) -> Vec<Finding> {
    if !settings.detects_text() {
        return Vec::new();
    }
    let mut findings = Vec::new();
    let mut detector = detect::Detector::default();
    let mut widths = Vec::new();
    let mut text = String::new();
    let mut segments = Vec::new();
    crate::ocr::for_each_line(boxes, |runs| {
        if let [b] = runs {
            let (chars, hits) = detector.scan(b.text.trim(), settings);
            if hits.is_empty() {
                return;
            }
            let segment = layout::Segment { chars: 0..chars.len(), rect: b.rect };
            layout::append_findings(&mut findings, &mut widths, &[segment], chars, hits);
        } else {
            layout::join_runs(runs, &mut text, &mut segments);
            let (chars, hits) = detector.scan(&text, settings);
            if !hits.is_empty() {
                layout::append_findings(&mut findings, &mut widths, &segments, chars, hits);
            }
        }
    });
    findings
}

/// [`find_in_text`] over lines already grouped with [`ocr_lines`].
pub fn find_in_lines(lines: &[OcrLine], settings: &RedactSettings) -> Vec<Finding> {
    let mut findings = Vec::new();
    if !settings.detects_text() {
        return findings;
    }
    let mut detector = detect::Detector::default();
    let mut widths = Vec::new();
    for line in lines {
        let (chars, hits) = detector.scan(&line.text, settings);
        layout::append_findings(&mut findings, &mut widths, &line.segments, chars, hits);
    }
    findings
}

/// Whole-line findings for AI-flagged `(line, category)` pairs, skipping
/// lines a local detector already covered completely.
pub fn findings_for_lines(lines: &[OcrLine], flagged: &[(usize, Category)], existing: &[Finding]) -> Vec<Finding> {
    flagged
        .iter()
        .filter_map(|&(i, category)| {
            let line = lines.get(i)?;
            let p = line.rect.height() * TEXT_PAD;
            let rect = line.rect.inset(-p, -p * 0.8);
            let covered = existing.iter().flat_map(|f| f.rects.iter()).any(|r| r.contains_rect(&rect));
            (!covered).then(|| Finding { category, rects: vec![rect] })
        })
        .collect()
}

/// Face boxes as findings, padded by 10 % so hair and chin are covered.
pub fn face_findings(faces: &[Rect]) -> Vec<Finding> {
    faces
        .iter()
        .map(|r| {
            let r = r.normalized();
            Finding { category: Category::Face, rects: vec![r.inset(-r.width() * 0.1, -r.height() * 0.1)] }
        })
        .collect()
}

/// The visible part of the editor when Smart Redact was invoked. Keep
/// annotation text and undo history out of the detector request.
#[derive(Debug, Clone)]
pub struct RedactionScope {
    visible: Rect,
    covered: Vec<Rect>,
}

impl RedactionScope {
    pub fn from_document(doc: &Document) -> Self {
        let covered = doc
            .items()
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Redact { rect, .. } => Some(rect.normalized()),
                _ => None,
            })
            .collect();
        Self { visible: doc.visible_rect(), covered }
    }

    /// OCR runs can span many words. Even a small overlap can hide a
    /// sensitive word, so never send a partially visible run to the model.
    pub fn for_ai(&self, boxes: &[TextBox], scale: f64) -> Vec<TextBox> {
        if !scale.is_finite() || scale <= 0.0 {
            return Vec::new();
        }
        boxes
            .iter()
            .filter(|b| {
                let r = b.rect.normalized();
                let rect = Rect::new(r.min_x() / scale, r.min_y() / scale, r.width() / scale, r.height() / scale);
                rect.area() > 0.0
                    && self.visible.contains_rect(&rect)
                    && !self.covered.iter().any(|mask| mask.intersection(&rect).is_some())
            })
            .cloned()
            .collect()
    }

    /// Local detection can still protect the visible part of a clipped
    /// line. Count only regions that would actually be added to the image.
    pub fn pending(&self, findings: &[Finding], scale: f64) -> Vec<Rect> {
        let mut rects = redaction_rects(findings, scale, self.visible);
        rects.retain(|r| !self.covered.iter().any(|mask| mask.contains_rect(r)));
        rects
    }
}

/// Manual review can ignore findings outside the crop.
pub fn redaction_rects(findings: &[Finding], scale: f64, canvas: Rect) -> Vec<Rect> {
    let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    remove_contained(mapped_rects(findings, s, canvas).flatten().collect())
}

/// Automatic output is allowed only if every hit can be covered. Keep
/// a successful empty scan distinct from a lost or too-small rectangle.
pub fn auto_redaction_rects(findings: &[Finding], scale: f64, canvas: Rect) -> Option<Vec<Rect>> {
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    // Most findings cover one box. A split match can still grow this buffer.
    let mut rects = Vec::with_capacity(findings.len());
    for rect in mapped_rects(findings, scale, canvas) {
        rects.push(rect?);
    }
    Some(remove_contained(rects))
}

fn mapped_rects(findings: &[Finding], scale: f64, canvas: Rect) -> impl Iterator<Item = Option<Rect>> + '_ {
    findings.iter().flat_map(|f| &f.rects).map(move |r| {
        if ![r.origin.x, r.origin.y, r.width(), r.height()].iter().all(|n| n.is_finite()) {
            return None;
        }
        let r = r.normalized();
        Rect::new(r.min_x() / scale, r.min_y() / scale, r.width() / scale, r.height() / scale)
            .intersection(&canvas)
            .filter(|r| r.width() >= 1.0 && r.height() >= 1.0)
    })
}

fn remove_contained(mut all: Vec<Rect>) -> Vec<Rect> {
    let ordered = all.windows(2).all(|pair| {
        let (left, right) = (&pair[0], &pair[1]);
        left.max_y() <= right.min_y()
            || (left.min_y() == right.min_y()
                && left.max_y() == right.max_y()
                && left.min_x() < right.min_x()
                && left.max_x() < right.max_x())
    });
    // Preserve largest-first output and input order for equal areas.
    all.sort_by(|a, b| b.area().total_cmp(&a.area()));
    if ordered {
        return all;
    }
    if all.len() < 32 {
        let mut out: Vec<Rect> = Vec::new();
        for r in all {
            if !out.iter().any(|o| o.contains_rect(&r)) {
                out.push(r);
            }
        }
        return out;
    }

    // A container must begin at or above its child. Sweep from the top,
    // keeping only masks that can still reach this row. Stable ties (even
    // for ±0) put an eligible container first when both tops coincide.
    let mut order: Vec<_> = (0..all.len()).collect();
    order.sort_by(|&a, &b| all[a].min_y().partial_cmp(&all[b].min_y()).unwrap_or(std::cmp::Ordering::Equal));
    let mut active = Vec::<usize>::new();
    let mut keep = vec![false; all.len()];
    for i in order {
        let r = &all[i];
        active.retain(|&j| all[j].max_y() >= r.min_y());
        if !active.iter().any(|&j| j < i && all[j].contains_rect(r)) {
            active.push(i);
            keep[i] = true;
        }
    }
    all.into_iter().zip(keep).filter_map(|(r, keep)| keep.then_some(r)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tb(t: &str, x: f64, y: f64, w: f64) -> TextBox {
        TextBox::new(t, Rect::new(x, y, w, 20.0))
    }

    #[test]
    fn short_ipv4_and_dense_lines_match_scalar_rects_in_both_ocr_paths() {
        let boxes = [
            tb("0.0.0.0", 0.0, 0.0, 90.0),
            tb("標籤", 0.0, 40.0, 40.0),
            tb("1.2.3.4", 50.0, 40.0, 90.0),
            tb("1.2.3", 0.0, 80.0, 60.0),
            tb("中 0.0.0.0 · 1.2.3.4 / 192.0.2.1 後", 4.5, 120.0, 430.25),
            tb("1.2.3.4, 0.0.0.0 🙂", 9.0, 160.0, 210.75),
        ];
        let lines = ocr_lines(&boxes);
        let mut settings = RedactSettings::default();
        for ip_address in [true, false] {
            settings.ip_address = ip_address;
            let mut expected = Vec::new();
            for line in &lines {
                for hit in detect(&line.text, |c| settings.enabled(c)) {
                    assert_eq!(hit.category, Category::IpAddress);
                    let rects = layout::hit_rects(line, hit.range, TEXT_PAD);
                    expected.push(Finding { category: hit.category, rects });
                }
            }
            assert_eq!(expected.len(), if ip_address { 7 } else { 0 });
            assert_eq!(find_in_text(&boxes, &settings), expected);
            assert_eq!(find_in_lines(&lines, &settings), expected);
        }
    }

    #[test]
    fn ipv4_checks_each_octet_and_the_trailing_boundary() {
        let ips = |text: &str| detect(text, |c| c == Category::IpAddress);
        for invalid in
            ["01.2.3.4", "1.256.3.4", "1.2.3456.7", "1.2.3.1234", "1.2.3.", "1.2..4", "1.2.3.4.5", "1.2.3.4a"]
        {
            assert!(ips(invalid).is_empty(), "{invalid}");
        }
        let hits = ips("字 255.0.1.2. 1.2.3.4");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].range, 2..11);
        assert_eq!(hits[1].range, 13..20);
    }

    #[test]
    fn automatic_output_requires_all_hits_to_be_renderable() {
        let canvas = Rect::new(0.0, 0.0, 100.0, 100.0);
        let mapped = |rects| auto_redaction_rects(&[Finding { category: Category::Face, rects }], 2.0, canvas);
        assert_eq!(auto_redaction_rects(&[], 2.0, canvas), Some(vec![]));
        let valid = Rect::new(20.0, 20.0, 30.0, 30.0);
        assert_eq!(mapped(vec![valid, valid]), Some(vec![Rect::new(10.0, 10.0, 15.0, 15.0)]));
        for lost in
            [Rect::new(1.0, 1.0, 1.0, 5.0), Rect::new(250.0, 0.0, 10.0, 12.0), Rect::new(f64::NAN, 0.0, 8.0, 12.0)]
        {
            assert_eq!(mapped(vec![lost]), None);
            assert_eq!(mapped(vec![valid, lost]), None);
        }
    }

    #[test]
    fn disjoint_rows_keep_touching_masks_but_not_hidden_duplicates() {
        let rows: Vec<_> = (0..40).map(|i| Rect::new((i % 4) as f64 * 8.0, (i / 4) as f64 * 8.0, 8.0, 8.0)).collect();
        assert_eq!(remove_contained(rows.clone()), rows);
        let mut duplicate = rows.clone();
        duplicate.push(rows[3]);
        assert_eq!(remove_contained(duplicate), rows);

        // The first and last masks overlap even though consecutive masks
        // look separated horizontally, then vertically.
        let tall = Rect::new(0.0, 0.0, 8.0, 24.0);
        let beside = Rect::new(8.0, 0.0, 8.0, 8.0);
        assert_eq!(remove_contained(vec![tall, beside, rows[4]]), [tall, beside]);
    }

    #[test]
    fn many_masks_keep_area_order_ties_and_partial_overlaps() {
        let mut input = Vec::new();
        let mut expected = Vec::new();
        for row in (0..24).rev() {
            let outer = Rect::new(5.0, row as f64 * 40.0, 40.0, 20.0);
            let partial = outer.offset(30.0, -2.0);
            input.extend([outer.inset(2.0, 2.0), outer, partial, outer]);
            expected.extend([outer, partial]);
        }
        let tall = Rect::new(100.0, 0.0, 20.0, 960.0);
        input.extend([Rect::new(100.0, -0.0, 10.0, 20.0), tall, tall.inset(1.0, 400.0)]);
        expected.insert(0, tall);
        assert_eq!(remove_contained(input), expected);
    }

    #[test]
    fn numeric_candidates_keep_separators_and_unicode_offsets() {
        let boxes = [
            tb("0.0.0.0", 260.0, 0.0, 100.0),
            tb("行+0", 0.0, 0.0, 40.0),
            tb("000-0000 文", 60.0, 0.0, 160.0),
            tb("1a2b3c4d5e6f7g8", 0.0, 40.0, 240.0),
        ];
        let lines = ocr_lines(&boxes);
        assert_eq!(lines[0].text, "行+0 000-0000 文 0.0.0.0");
        let hits = detect::detect(&lines[0].text, |_| true);
        assert_eq!(hits.len(), 2);
        assert_eq!((hits[0].category, hits[0].range.clone()), (Category::Phone, 1..12));
        assert_eq!((hits[1].category, hits[1].range.clone()), (Category::IpAddress, 15..22));
        let settings = RedactSettings::default();
        let findings = find_in_text(&boxes, &settings);
        assert_eq!(findings, find_in_lines(&lines, &settings));
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].rects.len(), 2);
        assert_eq!(findings[1].rects.len(), 1);
    }

    #[test]
    fn multiple_hits_reuse_character_offsets_only_within_their_line() {
        let boxes = [
            tb("🙂 郵件 a@example.org", 0.0, 0.0, 200.0),
            tb("地址 192.0.2.42", 210.0, 0.0, 150.0),
            tb("b@example.org", 0.0, 40.0, 120.0),
        ];
        let lines = ocr_lines(&boxes);
        let findings = find_in_lines(&lines, &RedactSettings::default());
        assert_eq!(findings.len(), 3);
        for (finding, line, range) in [(&findings[0], 0, 5..18), (&findings[1], 0, 22..32), (&findings[2], 1, 0..13)] {
            assert_eq!(finding.rects, layout::hit_rects(&lines[line], range, TEXT_PAD));
        }
    }

    #[test]
    fn streaming_and_review_match_scalar_rects_for_every_text_setting() {
        // One email contains an IP address. Disabling email must restore
        // that shorter match. The phone number spans a synthetic joiner.
        let mut page = vec![
            tb("   ", 2.0, 100.0, 4.0),
            tb("  郵件🙂 192.0.2.1@example.org, a@b.co 0.0.0.0  ", 1.25, 80.0, 387.125),
            tb("無匹配", 0.0, 40.0, 40.0),
            tb(" a@example.org ", 5.0, 0.0, 101.3),
        ];
        for split in [false, true] {
            if split {
                page.extend([tb("0000", 90.0, 120.0, 39.2), tb("+0000", 0.0, 120.0, 44.0)]);
            }
            let lines = ocr_lines(&page);
            for mask in 0..1usize << Category::TEXT.len() {
                let mut settings = RedactSettings::default();
                for (i, category) in Category::TEXT.into_iter().enumerate() {
                    settings.set(category, mask & (1 << i) != 0);
                }
                let mut expected = Vec::new();
                for line in &lines {
                    for hit in detect(&line.text, |c| settings.enabled(c)) {
                        let rects = layout::hit_rects(line, hit.range, TEXT_PAD);
                        expected.push(Finding { category: hit.category, rects });
                    }
                }
                if split && settings.phone {
                    assert_eq!(expected.last().unwrap().rects.len(), 2);
                }
                assert_eq!(find_in_text(&page, &settings), expected);
                assert_eq!(find_in_lines(&lines, &settings), expected);
            }
        }
    }

    #[test]
    fn text_checks_are_independent_of_faces_and_optional_ai() {
        let mut settings = RedactSettings { ai_check: true, ..Default::default() };
        for category in Category::TEXT {
            settings.set(category, false);
        }
        assert!(!settings.detects_text());
        assert!(settings.faces);
        for category in Category::TEXT {
            settings.set(category, true);
            assert!(settings.detects_text());
            settings.set(category, false);
        }
    }

    #[test]
    fn review_counts_only_visible_new_regions_and_keeps_partial_runs_local() {
        use crate::annotate::Style;
        use crate::geometry::Size;
        let mut doc = Document::new(Size::new(100.0, 100.0));
        doc.set_crop(Some(Rect::new(10.0, 0.0, 80.0, 100.0)));
        let mask = Rect::new(20.0, 0.0, 10.0, 40.0);
        doc.add(Shape::Redact { rect: mask, mode: RedactMode::Blur }, Style::default());
        let scope = RedactionScope::from_document(&doc);
        let boxes = [
            tb("outside", 0.0, 0.0, 10.0),
            tb("partial", 15.0, 0.0, 10.0),
            tb("covered", 42.0, 0.0, 10.0),
            tb("overlap", 59.0, 0.0, 100.0),
            tb("visible", 80.0, 20.0, 20.0),
        ];
        let ai = scope.for_ai(&boxes, 2.0);
        assert_eq!(ai.len(), 1);
        assert_eq!(ai[0].text, "visible");
        let hits = [Finding { category: Category::Other, rects: boxes.iter().map(|b| b.rect).collect() }];
        let pending = scope.pending(&hits, 2.0);
        assert_eq!(pending.len(), 3);
        assert!(pending.iter().all(|r| doc.visible_rect().contains_rect(r) && !mask.contains_rect(r)));
    }

    #[test]
    fn a_second_review_skips_existing_masks_until_undo() {
        use crate::annotate::Editor;
        use crate::geometry::Size;
        let mut editor = Editor::new(Size::new(160.0, 90.0));
        let hits = face_findings(&[Rect::new(16.0, 12.0, 60.0, 48.0)]);
        let pending = |editor: &Editor| RedactionScope::from_document(editor.document()).pending(&hits, 2.0);
        let first = pending(&editor);
        assert_eq!(first.len(), 1);
        editor.add_redactions(&first, RedactMode::Pixelate);
        assert!(pending(&editor).is_empty());
        editor.undo();
        assert_eq!(pending(&editor), first);
    }

    #[test]
    fn settings_default_and_old_files_load() {
        let s: RedactSettings = toml::from_str("").unwrap();
        assert_eq!(s, RedactSettings::default());
        assert!(s.email && s.faces && !s.ai_check && !s.auto_redact && s.mode == RedactMode::Pixelate);
        let s: RedactSettings = toml::from_str("phone = false\nmode = \"blur\"").unwrap();
        assert!(!s.phone && s.email && s.mode == RedactMode::Blur);
        let mut s = RedactSettings::default();
        for c in Category::TEXT {
            s.set(c, false);
            assert!(!s.enabled(c));
        }
        assert!(s.enabled(Category::Other) && s.enabled(Category::Face));
    }

    #[test]
    fn finds_and_maps_text() {
        let boxes =
            [tb("Email: jane@example.com", 0.0, 0.0, 230.0), tb("Version 2.4.1 · 2024-05-01", 0.0, 40.0, 260.0)];
        let f = find_in_text(&boxes, &RedactSettings::default());
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].category, Category::Email);
        let r = f[0].rects[0];
        assert!(r.min_x() > 50.0 && r.min_x() < 80.0 && r.max_x() > 225.0);
        let off = RedactSettings { email: false, ..Default::default() };
        assert!(find_in_text(&boxes, &off).is_empty());
    }

    #[test]
    fn ai_lines_and_faces_become_findings() {
        let lines = ocr_lines(&[tb("John Smith", 0.0, 0.0, 100.0), tb("12 Baker Street", 0.0, 40.0, 150.0)]);
        let f = findings_for_lines(&lines, &[(1, Category::Other), (7, Category::Other)], &[]);
        assert_eq!(f.len(), 1);
        assert!(f[0].rects[0].contains_rect(&lines[1].rect));
        let faces = face_findings(&[Rect::new(10.0, 10.0, 100.0, 100.0)]);
        assert_eq!(faces[0].rects[0], Rect::new(0.0, 0.0, 120.0, 120.0));
    }

    #[test]
    fn rects_scale_clip_and_dedupe() {
        let findings = vec![
            Finding { category: Category::Face, rects: vec![Rect::new(-20.0, 0.0, 200.0, 100.0)] },
            Finding { category: Category::Email, rects: vec![Rect::new(10.0, 10.0, 20.0, 20.0)] },
            Finding { category: Category::Phone, rects: vec![Rect::new(300.0, 300.0, 40.0, 20.0)] },
        ];
        let rects = redaction_rects(&findings, 2.0, Rect::new(0.0, 0.0, 500.0, 500.0));
        assert_eq!(rects, vec![Rect::new(0.0, 0.0, 90.0, 50.0), Rect::new(150.0, 150.0, 20.0, 10.0)]);
    }
}
