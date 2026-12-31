//! Reusable drawing defaults. A template has no annotation ID, geometry,
//! image or text. Its local file is independent of editable documents.

use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{StrokeWidth, Style, Tool, ToolOptions, OPACITY_MAX, OPACITY_MIN, PALETTE};
use crate::color::Rgb8;
use crate::lumora_doc::{DashDto, FillDto, HeadsDto, WidthDto};

/// The single user slot, stored beside the app's settings.
pub const TEMPLATE_FILE: &str = "annotation-template.json";

/// Only the options used by this tool travel with it. In particular a
/// saved pen cannot silently change the next arrow's heads or curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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

    /// Invalid or missing templates must never prevent opening an editor.
    pub fn load(path: &Path) -> Option<Self> {
        const MAX_BYTES: u64 = 4096;
        // Bound work on editor open, even if the file grows between checks.
        let meta = fs::symlink_metadata(path).ok()?;
        if !meta.is_file() || meta.len() > MAX_BYTES {
            return None;
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        fs::File::open(path).ok()?.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > MAX_BYTES {
            return None;
        }
        let template: Self = serde_json::from_slice(&bytes).ok()?;
        (OPACITY_MIN..=OPACITY_MAX).contains(&template.opacity).then_some(template)
    }

    /// Replace the slot atomically. Deletion of an empty slot is harmless.
    pub fn store(path: &Path, template: Option<Self>) -> io::Result<()> {
        let Some(template) = template else {
            return match fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            };
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec(&template)?;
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
        let original = Some(AnnotationTemplate::blue_box());
        let next = Some(AnnotationTemplate::red_arrow());
        AnnotationTemplate::store(&path, original).unwrap();
        fs::write(&tmp, b"occupied").unwrap();
        assert!(AnnotationTemplate::store(&path, next).is_err());
        assert_eq!(fs::read(&tmp).unwrap(), b"occupied");
        assert_eq!(AnnotationTemplate::load(&path), original);
        fs::remove_file(&tmp).unwrap();
        AnnotationTemplate::store(&path, None).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(AnnotationTemplate::store(&path, next).is_err());
        assert!(!tmp.exists());
        fs::remove_dir(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn local_slot_saves_only_appearance_replaces_and_deletes() {
        let dir = std::env::temp_dir().join(format!("lumora-template-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("prefs").join(TEMPLATE_FILE);
        assert_eq!(AnnotationTemplate::load(&path), None);
        let mut ed = editor();
        ed.set_tool(Tool::Text);
        ed.set_options(ToolOptions { text_background: true, ..Default::default() });
        ed.commit_text(None, Point::new(167.5, 83.5), "sample label", Size::new(95.0, 40.0));
        let saved = ed.annotation_template().unwrap();
        AnnotationTemplate::store(&path, Some(saved)).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("sample label") && !raw.contains("167.5") && !raw.contains("83.5"));
        let mut other = editor();
        other.use_template(AnnotationTemplate::load(&path).unwrap());
        assert_eq!(other.tool(), Tool::Text);
        assert!(other.options().text_background && other.document().is_empty());
        let replacement = AnnotationTemplate::red_arrow();
        AnnotationTemplate::store(&path, Some(replacement)).unwrap();
        assert_eq!(AnnotationTemplate::load(&path), Some(replacement));
        for invalid in ["{}", "broken", &raw.replace("\"opacity\":100", "\"opacity\":0"), &" ".repeat(4097)] {
            fs::write(&path, invalid).unwrap();
            assert_eq!(AnnotationTemplate::load(&path), None);
        }
        AnnotationTemplate::store(&path, None).unwrap();
        assert!(!path.exists());
        AnnotationTemplate::store(&path, None).unwrap();
        fs::remove_dir(path.parent().unwrap()).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
