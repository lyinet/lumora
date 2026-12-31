//! Reusable drawing defaults. A template has no annotation ID, geometry,
//! image or text. Its local file is independent of editable documents.

use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{StrokeWidth, Style, Tool, ToolOptions, OPACITY_MAX, OPACITY_MIN, PALETTE};
use crate::color::Rgb8;
use crate::lumora_doc::{DashDto, FillDto, HeadsDto, WidthDto};

/// Personal templates live beside the app settings, including legacy single slots.
pub const TEMPLATE_FILE: &str = "annotation-template.json";

/// Built-ins do not count toward this limit.
pub const MAX_TEMPLATES: usize = 8;
pub const MAX_NAME_CHARS: usize = 32;
const MAX_BYTES: u64 = 4096;

/// Only the options used by this tool travel with it. In particular a
/// saved pen cannot silently change the next arrow's heads or curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Kind {
    Arrow { curved: bool, heads: HeadsDto, dash: DashDto },
    Rect { rounded: bool, fill: FillDto, dash: DashDto },
    Ellipse { fill: FillDto, dash: DashDto },
    Line { dash: DashDto },
    Pen,
    Highlighter,
    Text { background: bool },
    Step,
}

/// A drawing tool and its appearance, also the on-disk template format.
/// The live document types remain independent of serialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnnotationTemplate {
    kind: Kind,
    color: [u8; 3],
    width: WidthDto,
    opacity: u8,
}

impl AnnotationTemplate {
    fn new(kind: Kind, style: Style) -> Self {
        let Rgb8 { r, g, b } = style.color;
        Self { kind, color: [r, g, b], width: style.width.into(), opacity: style.opacity }
    }

    pub fn red_arrow() -> Self {
        Self::new(
            Kind::Arrow { curved: false, heads: HeadsDto::Filled, dash: DashDto::Solid },
            Style::new(PALETTE[0], StrokeWidth::Thick),
        )
    }

    pub fn blue_box() -> Self {
        Self::new(
            Kind::Rect { rounded: true, fill: FillDto::Translucent, dash: DashDto::Solid },
            Style::new(PALETTE[3], StrokeWidth::Medium),
        )
    }

    pub fn yellow_highlighter() -> Self {
        Self::new(Kind::Highlighter, Style::new(PALETTE[1], StrokeWidth::Medium))
    }

    pub(super) fn capture(tool: Tool, style: Style, options: ToolOptions) -> Option<Self> {
        let dash = style.dash.into();
        let fill = style.fill.into();
        let kind = match tool {
            Tool::Arrow => Kind::Arrow { curved: options.curved_arrow, heads: style.heads.into(), dash },
            Tool::Rect => Kind::Rect { rounded: options.rounded_rect, fill, dash },
            Tool::Ellipse => Kind::Ellipse { fill, dash },
            Tool::Line => Kind::Line { dash },
            Tool::Pen => Kind::Pen,
            Tool::Highlighter => Kind::Highlighter,
            Tool::Text => Kind::Text { background: options.text_background },
            Tool::Step => Kind::Step,
            Tool::Select | Tool::Crop | Tool::Redact | Tool::Spotlight => return None,
        };
        Some(Self::new(kind, style))
    }

    pub fn tool(self) -> Tool {
        match self.kind {
            Kind::Arrow { .. } => Tool::Arrow,
            Kind::Rect { .. } => Tool::Rect,
            Kind::Ellipse { .. } => Tool::Ellipse,
            Kind::Line { .. } => Tool::Line,
            Kind::Pen => Tool::Pen,
            Kind::Highlighter => Tool::Highlighter,
            Kind::Text { .. } => Tool::Text,
            Kind::Step => Tool::Step,
        }
    }

    pub fn color(self) -> Rgb8 {
        let [r, g, b] = self.color;
        Rgb8::new(r, g, b)
    }

    pub(super) fn apply(self, style: &mut Style, options: &mut ToolOptions) {
        style.color = self.color();
        style.width = self.width.into();
        style.opacity = super::style::clamp_opacity(self.opacity);
        match self.kind {
            Kind::Arrow { curved, heads, dash } => {
                options.curved_arrow = curved;
                style.heads = heads.into();
                style.dash = dash.into();
            }
            Kind::Rect { rounded, fill, dash } => {
                options.rounded_rect = rounded;
                style.fill = fill.into();
                style.dash = dash.into();
            }
            Kind::Ellipse { fill, dash } => {
                style.fill = fill.into();
                style.dash = dash.into();
            }
            Kind::Line { dash } => style.dash = dash.into(),
            Kind::Text { background } => options.text_background = background,
            Kind::Pen | Kind::Highlighter | Kind::Step => {}
        }
    }
}

/// The name is the only user-entered string in the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedTemplate {
    pub name: String,
    pub template: AnnotationTemplate,
}

/// Insertion order is also the order in both editor menus.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct TemplateLibrary {
    entries: Vec<NamedTemplate>,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum StoredTemplates {
    Library { entries: Vec<NamedTemplate> },
    Legacy(AnnotationTemplate),
}

impl TemplateLibrary {
    pub fn entries(&self) -> &[NamedTemplate] {
        &self.entries
    }

    pub fn is_full(&self) -> bool {
        self.entries.len() >= MAX_TEMPLATES
    }

    fn name_available(&self, name: &str, except: Option<usize>) -> bool {
        if name.is_empty()
            || name.chars().count() > MAX_NAME_CHARS
            || name.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            return false;
        }
        let key = name.to_lowercase();
        !self.entries.iter().enumerate().any(|(i, e)| Some(i) != except && e.name.to_lowercase() == key)
    }

    /// Trim surrounding whitespace and reject duplicate names without replacing a slot.
    pub fn add(&mut self, name: &str, template: AnnotationTemplate) -> bool {
        let name = name.trim();
        if self.is_full() || !self.name_available(name, None) {
            return false;
        }
        self.entries.push(NamedTemplate { name: name.to_owned(), template });
        true
    }

    pub fn rename(&mut self, index: usize, name: &str) -> bool {
        let name = name.trim();
        if !self.name_available(name, Some(index)) {
            return false;
        }
        let Some(entry) = self.entries.get_mut(index) else { return false };
        entry.name = name.to_owned();
        true
    }

    pub fn replace(&mut self, index: usize, template: AnnotationTemplate) -> bool {
        let Some(entry) = self.entries.get_mut(index) else { return false };
        entry.template = template;
        true
    }

    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.entries.len() {
            return false;
        }
        self.entries.remove(index);
        true
    }

    /// Read legacy data in memory. Only a successful edit rewrites the file.
    /// A missing file is an empty library, a broken file is an error.
    pub fn load(path: &Path, legacy_name: &str) -> io::Result<Self> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid annotation templates");
        let meta = match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            other => other?,
        };
        if !meta.is_file() || meta.len() > MAX_BYTES {
            return Err(invalid());
        }
        let mut bytes = Vec::new();
        fs::File::open(path)?.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(invalid());
        }
        let entries = match serde_json::from_slice(&bytes).map_err(|_| invalid())? {
            StoredTemplates::Library { entries } => entries,
            StoredTemplates::Legacy(template) => vec![NamedTemplate { name: legacy_name.to_owned(), template }],
        };
        let mut library = Self::default();
        for entry in entries {
            if !(OPACITY_MIN..=OPACITY_MAX).contains(&entry.template.opacity)
                || !library.add(&entry.name, entry.template)
            {
                return Err(invalid());
            }
        }
        Ok(library)
    }

    /// Re-read before comparing with this editor's snapshot. A legacy slot
    /// has no stored name, so reuse the label the editor saw at open time.
    /// Named slots always use the on-disk names, including external renames.
    pub fn reload_for_edit(&self, path: &Path, fallback: &str) -> io::Result<Self> {
        let legacy_name = match self.entries() {
            [slot] => slot.name.as_str(),
            _ => fallback,
        };
        Self::load(path, legacy_name)
    }

    /// Replace the file atomically. Deleting the last slot removes the file.
    pub fn store(&self, path: &Path) -> io::Result<()> {
        if self.entries.is_empty() {
            return match fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            };
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "annotation templates too large"));
        }
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        // Never truncate a pre-existing file. Only clean up a temp file we created.
        let mut file = fs::File::create_new(&tmp)?;
        let result = file.write_all(&bytes);
        drop(file);
        let result = result.and_then(|()| fs::rename(&tmp, path));
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotate::{ArrowHeads, Dash, Editor, Effect, Fill, Input, Shape};
    use crate::{Point, Size};

    fn editor() -> Editor {
        Editor::new(Size::new(400.0, 240.0))
    }

    fn draw(ed: &mut Editor) {
        ed.handle(Input::Down { at: Point::new(21.0, 32.0), clicks: 1, shift: false });
        let at = Point::new(202.0, 129.0);
        ed.handle(Input::Drag { at, shift: false });
        ed.handle(Input::Up { at, shift: false });
    }

    #[test]
    fn builtins_arm_the_next_drawing_without_editing_existing_marks() {
        let mut ed = editor();
        ed.use_template(AnnotationTemplate::red_arrow());
        assert!(!ed.document().history().can_undo());
        draw(&mut ed);
        let arrow = ed.document().items()[0].clone();
        assert!(matches!(arrow.shape, Shape::Arrow { control: None, .. }));
        assert_eq!(arrow.style, Style::new(PALETTE[0], StrokeWidth::Thick));
        let revision = ed.document().revision();
        assert_eq!(ed.use_template(AnnotationTemplate::blue_box()), Effect::Redraw);
        assert_eq!(ed.selected(), None);
        assert_eq!(ed.document().revision(), revision);
        draw(&mut ed);
        let rect = &ed.document().items()[1];
        assert!(matches!(rect.shape, Shape::Rect { rounded: true, .. }));
        assert_eq!(rect.style.fill, Fill::Translucent);
        assert_eq!(rect.style.color, PALETTE[3]);
        ed.undo();
        assert_eq!(ed.document().items(), &[arrow]);
        ed.use_template(AnnotationTemplate::yellow_highlighter());
        assert!(ed.document().history().can_redo());
        draw(&mut ed);
        let stroke = &ed.document().items()[1];
        assert!(matches!(stroke.shape, Shape::Highlighter { .. }));
        assert_eq!(stroke.style.color, PALETTE[1]);
    }

    #[test]
    fn selected_shape_wins_over_tool_defaults_even_after_undo() {
        let mut ed = editor();
        ed.set_options(ToolOptions { curved_arrow: true, ..Default::default() });
        ed.set_heads(ArrowHeads::Both);
        ed.set_dash(Dash::Dotted);
        ed.set_color(Rgb8::new(12, 34, 56));
        ed.set_opacity(63);
        ed.set_width(StrokeWidth::Thin);
        let expected = ed.annotation_template().unwrap();
        draw(&mut ed);
        ed.set_tool(Tool::Select);
        ed.set_color(PALETTE[0]);
        ed.undo();
        ed.set_options(ToolOptions::default());
        ed.undo();
        assert_eq!(ed.annotation_template(), Some(expected));
        let mut other = editor();
        other.use_template(expected);
        draw(&mut other);
        assert_eq!(ed.document().items(), other.document().items());
    }

    #[test]
    fn round_trip_all_supported_tools_without_changing_unrelated_options() {
        let mut ed = editor();
        ed.set_options(ToolOptions {
            curved_arrow: true,
            rounded_rect: true,
            text_background: true,
            ..Default::default()
        });
        ed.set_fill(Fill::Solid);
        ed.set_heads(ArrowHeads::Open);
        ed.set_dash(Dash::Dashed);
        ed.set_opacity(48);
        for tool in Tool::ALL {
            ed.set_tool(tool);
            let template = ed.annotation_template();
            assert_eq!(template.is_some(), tool.uses_color());
            let Some(template) = template else { continue };
            let json = serde_json::to_vec(&template).unwrap();
            let mut other = editor();
            other.use_template(serde_json::from_slice(&json).unwrap());
            assert_eq!(other.tool(), tool);
            assert_eq!(other.annotation_template(), Some(template));
            assert_eq!(other.options().rounded_rect, tool == Tool::Rect);
            assert_eq!(other.options().curved_arrow, tool == Tool::Arrow);
            assert_eq!(other.options().text_background, tool == Tool::Text);
            assert_eq!(other.style().dash == Dash::Dashed, tool.uses_dash());
            assert_eq!(other.style().fill == Fill::Solid, tool.uses_fill());
            assert_eq!(other.style().heads == ArrowHeads::Open, tool == Tool::Arrow);
        }
    }

    #[test]
    fn gestures_crops_and_selected_redactions_are_protected() {
        let mut ed = editor();
        let template = AnnotationTemplate::blue_box();
        ed.set_tool(Tool::Crop);
        let pending = ed.pending_crop();
        assert_eq!(ed.use_template(template), Effect::None);
        assert_eq!(ed.pending_crop(), pending);
        ed.set_tool(Tool::Redact);
        draw(&mut ed);
        ed.set_tool(Tool::Arrow);
        assert!(ed.selected().is_some());
        assert_eq!(ed.annotation_template(), None);
        let at = Point::new(300.0, 200.0);
        ed.handle(Input::Down { at, clicks: 1, shift: false });
        assert!(ed.is_interacting());
        assert_eq!(ed.annotation_template(), None);
        assert_eq!(ed.use_template(template), Effect::None);
        assert_eq!(ed.tool(), Tool::Arrow);
        assert!(ed.is_interacting());
    }

    #[test]
    fn failed_replace_preserves_existing_files_and_cleans_up_its_own_temp() {
        let dir = std::env::temp_dir().join(format!("lumora-template-failure-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join(TEMPLATE_FILE);
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let mut original = TemplateLibrary::default();
        assert!(original.add("First", AnnotationTemplate::blue_box()));
        let mut next = original.clone();
        assert!(next.add("Second", AnnotationTemplate::red_arrow()));
        original.store(&path).unwrap();
        fs::write(&tmp, b"occupied").unwrap();
        assert!(next.store(&path).is_err());
        assert_eq!(fs::read(&tmp).unwrap(), b"occupied");
        assert_eq!(TemplateLibrary::load(&path, "Legacy").unwrap(), original);
        fs::remove_file(&tmp).unwrap();
        TemplateLibrary::default().store(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(next.store(&path).is_err());
        assert!(!tmp.exists());
        fs::remove_dir(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn named_slots_save_only_appearance_replace_and_delete() {
        let dir = std::env::temp_dir().join(format!("lumora-template-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("prefs").join(TEMPLATE_FILE);
        let mut library = TemplateLibrary::load(&path, "Legacy").unwrap();
        assert!(library.entries().is_empty());
        let mut ed = editor();
        ed.set_tool(Tool::Text);
        ed.set_options(ToolOptions { text_background: true, ..Default::default() });
        ed.commit_text(None, Point::new(167.5, 83.5), "sample label", Size::new(95.0, 40.0));
        let saved = ed.annotation_template().unwrap();
        assert!(library.add("Caption", saved));
        assert!(library.add("Blue", AnnotationTemplate::blue_box()));
        library.store(&path).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("sample label") && !raw.contains("167.5") && !raw.contains("83.5"));
        let mut other = editor();
        let mut loaded = TemplateLibrary::load(&path, "Legacy").unwrap();
        assert_eq!(loaded, library);
        other.use_template(loaded.entries()[0].template);
        assert_eq!(other.tool(), Tool::Text);
        assert!(other.options().text_background && other.document().is_empty());
        let replacement = AnnotationTemplate::red_arrow();
        assert!(loaded.replace(0, replacement));
        assert_eq!(loaded.entries()[0].name, "Caption");
        assert_eq!(loaded.entries()[0].template, replacement);
        assert!(loaded.rename(1, "框"));
        assert!(loaded.remove(0));
        loaded.store(&path).unwrap();
        let mut last = TemplateLibrary::load(&path, "Legacy").unwrap();
        assert_eq!(last.entries(), &[NamedTemplate { name: "框".into(), template: AnnotationTemplate::blue_box() }]);
        assert!(last.remove(0));
        last.store(&path).unwrap();
        assert!(!path.exists());
        last.store(&path).unwrap();
        fs::remove_dir(path.parent().unwrap()).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn first_edit_after_language_change_accepts_only_the_unchanged_legacy_slot() {
        let path = std::env::temp_dir().join(format!("legacy-language-{}.json", std::process::id()));
        let arrow = serde_json::to_vec(&AnnotationTemplate::red_arrow()).unwrap();
        fs::write(&path, &arrow).unwrap();
        let previous = TemplateLibrary::load(&path, "My Template").unwrap();
        let mut updated = previous.clone();
        assert!(updated.add("Review", AnnotationTemplate::blue_box()));
        assert_ne!(TemplateLibrary::load(&path, "我的範本").unwrap(), previous);
        assert_eq!(previous.reload_for_edit(&path, "我的範本").unwrap(), previous);
        assert_eq!(fs::read(&path).unwrap(), arrow);
        updated.store(&path).unwrap();
        assert_eq!(TemplateLibrary::load(&path, "我的模板").unwrap(), updated);
        assert_ne!(previous.reload_for_edit(&path, "我的範本").unwrap(), previous);

        let mut renamed = previous.clone();
        assert!(renamed.rename(0, "Other"));
        renamed.store(&path).unwrap();
        assert_ne!(previous.reload_for_edit(&path, "我的範本").unwrap(), previous);
        fs::write(&path, serde_json::to_vec(&AnnotationTemplate::blue_box()).unwrap()).unwrap();
        assert_ne!(previous.reload_for_edit(&path, "我的範本").unwrap(), previous);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn legacy_slot_migrates_only_on_edit_and_keeps_its_style() {
        let path = std::env::temp_dir().join(format!("legacy-template-{}.json", std::process::id()));
        // Fixed single-slot fixture, independent of the current serializer.
        let bytes = br#"{"kind":{"arrow":{"curved":false,"heads":"filled","dash":"solid"}},"color":[255,59,48],"width":"thick","opacity":100}"#;
        fs::write(&path, bytes).unwrap();
        let mut library = TemplateLibrary::load(&path, "我的範本").unwrap();
        assert_eq!(library.entries()[0].name, "我的範本");
        assert_eq!(library.entries()[0].template, AnnotationTemplate::red_arrow());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(library.add("Review", AnnotationTemplate::blue_box()));
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        fs::write(&tmp, "occupied").unwrap();
        assert!(library.store(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::remove_file(tmp).unwrap();
        library.store(&path).unwrap();
        assert_eq!(TemplateLibrary::load(&path, "My Template").unwrap(), library);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn names_capacity_and_invalid_indices_cannot_overwrite_another_slot() {
        let mut library = TemplateLibrary::default();
        let t = AnnotationTemplate::yellow_highlighter();
        assert!(library.add("  Review  ", t));
        assert_eq!(library.entries()[0].name, "Review");
        for name in [" ", "review", "ReView ", "a\nb", "a\0b", "a\u{2028}b", &"文".repeat(MAX_NAME_CHARS + 1)] {
            assert!(!library.add(name, t));
        }
        assert!(library.rename(0, "REVIEW"));
        for i in 1..MAX_TEMPLATES {
            assert!(library.add(&format!("{i}{}", "🟡".repeat(MAX_NAME_CHARS - 1)), t));
        }
        assert!(library.is_full());
        let snapshot = library.clone();
        assert!(!library.add("extra", t));
        assert!(!library.rename(1, " review "));
        assert!(!library.rename(0, " "));
        assert!(!library.rename(MAX_TEMPLATES, "New"));
        assert!(!library.replace(MAX_TEMPLATES, t));
        assert!(!library.remove(MAX_TEMPLATES));
        assert_eq!(snapshot, library);
        let path = std::env::temp_dir().join(format!("full-template-{}.json", std::process::id()));
        library.store(&path).unwrap();
        assert_eq!(TemplateLibrary::load(&path, "Legacy").unwrap(), library);
        fs::remove_file(path).unwrap();
        assert!(library.remove(2));
        assert!(library.add("extra", t));
        assert_eq!(library.entries()[2], snapshot.entries()[3]);
    }

    #[test]
    fn rejects_corrupt_oversized_or_ambiguous_files_as_a_whole() {
        let path = std::env::temp_dir().join(format!("bad-template-{}.json", std::process::id()));
        let t = AnnotationTemplate::blue_box();
        let mut bad = t;
        bad.opacity = 0;
        let entry = |name: &str| serde_json::json!({"name":name,"template":t});
        let many: Vec<_> = (0..=MAX_TEMPLATES).map(|i| entry(&i.to_string())).collect();
        for input in [
            "{}".to_owned(),
            "broken".to_owned(),
            " ".repeat(4097),
            serde_json::to_string(&bad).unwrap(),
            serde_json::json!({"entries":[entry("A"),entry("a")]}).to_string(),
            serde_json::json!({"entries":[entry("")]}).to_string(),
            serde_json::json!({"entries":[entry("A"),{"name":"B","template":bad}]}).to_string(),
            serde_json::json!({"entries":many}).to_string(),
            serde_json::json!({"entries":[entry("OK")], "image":"synthetic"}).to_string(),
        ] {
            fs::write(&path, &input).unwrap();
            assert!(TemplateLibrary::load(&path, "Legacy").is_err(), "{input}");
            assert_eq!(fs::read_to_string(&path).unwrap(), input);
        }
        fs::remove_file(path).unwrap();
    }
}
