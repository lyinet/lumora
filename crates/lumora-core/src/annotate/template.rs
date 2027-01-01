//! Reusable drawing defaults. A template has no annotation ID, geometry,
//! image or text. Its local file is independent of editable documents.

use std::cmp::Reverse;
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{de, Deserialize, Serialize};
use serde_json::Value;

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

    /// The same width control sets text size, badge diameter or stroke width.
    pub fn size_points(self) -> f64 {
        let width = StrokeWidth::from(self.width);
        match self.kind {
            Kind::Text { .. } => width.font_size(),
            Kind::Step => width.badge_diameter(),
            Kind::Highlighter => width.highlighter_points(),
            _ => width.points(),
        }
    }

    pub fn opacity(self) -> u8 {
        self.opacity
    }

    // Serde also accepts positional arrays for structs. The settings format
    // requires named fields for both the style and its tool-specific options.
    fn from_config(StyleValue(value): StyleValue) -> Option<Self> {
        match value.get("kind")? {
            Value::String(_) => {}
            Value::Object(kind) if kind.values().all(Value::is_object) => {}
            _ => return None,
        }
        serde_json::from_value(value).ok()
    }

    fn is_valid(self) -> bool {
        (OPACITY_MIN..=OPACITY_MAX).contains(&self.opacity)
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

/// Ordering within each of the two personal-template menu groups.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemplateSort {
    #[default]
    Recent,
    Name,
    MostUsed,
}

impl TemplateSort {
    fn is_recent(&self) -> bool {
        *self == Self::Recent
    }
}

/// Entries stay in storage order even when a menu is sorted or filtered.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TemplateLibrary {
    entries: Vec<NamedTemplate>,
    metadata: Vec<TemplateMetadata>,
    sort_order: TemplateSort,
}

/// Source indices for the visible groups, in display order within each group.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TemplateMenuGroups {
    pub pinned: Vec<usize>,
    pub unpinned: Vec<usize>,
}

impl TemplateMenuGroups {
    pub fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.pinned.iter().chain(&self.unpinned).copied()
    }

    pub fn is_empty(&self) -> bool {
        self.pinned.is_empty() && self.unpinned.is_empty()
    }

    /// The source slot when the menu offers exactly one personal template.
    pub fn only_index(&self) -> Option<usize> {
        match (self.pinned.as_slice(), self.unpinned.as_slice()) {
            ([index], []) | ([], [index]) => Some(*index),
            _ => None,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct TemplateMetadata {
    pinned: bool,
    last_used: Option<u64>,
    use_count: u64,
}

/// Counts the rows accepted from one template export and the rows discarded
/// because they were invalid, duplicated, or beyond the personal limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TemplateImportReport {
    pub imported: usize,
    pub skipped: usize,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum StoredTemplates {
    Library {
        entries: Vec<StoredEntry>,
        #[serde(default)]
        sort_order: TemplateSort,
    },
    Legacy(StyleValue),
}

// Consume an invalid row in full so the next row can still be decoded.
// Keep the library envelope and the legacy single-template format strict.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum StoredEntry {
    Named {
        name: String,
        template: StyleValue,
        #[serde(default)]
        pinned: bool,
        #[serde(default)]
        last_used: Option<u64>,
        #[serde(default)]
        use_count: u64,
    },
    Invalid(serde::de::IgnoredAny),
}

#[derive(Serialize)]
struct StoredEntryExport<'a> {
    name: &'a str,
    template: AnnotationTemplate,
    pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_used: Option<u64>,
    #[serde(skip_serializing_if = "is_zero")]
    use_count: u64,
}

fn is_zero(count: &u64) -> bool {
    *count == 0
}

#[derive(Serialize)]
struct StoredLibrary<'a> {
    entries: Vec<StoredEntryExport<'a>>,
    // Keep the default order implicit, as in libraries without sort preferences.
    #[serde(skip_serializing_if = "TemplateSort::is_recent")]
    sort_order: TemplateSort,
}

impl Serialize for TemplateLibrary {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let entries = self
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let metadata = self.metadata.get(index).copied().unwrap_or_default();
                StoredEntryExport {
                    name: &entry.name,
                    template: entry.template,
                    pinned: metadata.pinned,
                    last_used: metadata.last_used,
                    use_count: metadata.use_count,
                }
            })
            .collect();
        StoredLibrary { entries, sort_order: self.sort_order }.serialize(serializer)
    }
}

// A plain Value silently keeps the last occurrence of a key. Check each
// object while Serde still exposes every key, including nested tool options.
// StoredEntry's untagged fallback can then discard just the ambiguous row.
struct StyleValue(Value);

impl<'de> Deserialize<'de> for StyleValue {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct StyleVisitor;

        impl<'de> de::Visitor<'de> for StyleVisitor {
            type Value = StyleValue;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an annotation style with unique fields")
            }

            fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<StyleValue, M::Error> {
                let mut fields = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if fields.contains_key(&key) {
                        return Err(de::Error::custom("duplicate annotation style field"));
                    }
                    fields.insert(key, map.next_value::<StyleValue>()?.0);
                }
                Ok(StyleValue(Value::Object(fields)))
            }

            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<StyleValue, A::Error> {
                let mut items = Vec::new();
                while let Some(StyleValue(item)) = seq.next_element()? {
                    items.push(item);
                }
                Ok(StyleValue(Value::Array(items)))
            }

            fn visit_str<E: de::Error>(self, s: &str) -> Result<StyleValue, E> {
                Ok(StyleValue(s.into()))
            }

            fn visit_bool<E: de::Error>(self, b: bool) -> Result<StyleValue, E> {
                Ok(StyleValue(b.into()))
            }

            fn visit_u64<E: de::Error>(self, n: u64) -> Result<StyleValue, E> {
                Ok(StyleValue(n.into()))
            }
        }

        deserializer.deserialize_any(StyleVisitor)
    }
}

// Format controls, Unicode default-ignorables and blank fillers don't count
// towards visibility. Never strip them from a name containing visible text:
// joiners and variation selectors are part of valid emoji sequences.
fn is_visible_name_char(c: char) -> bool {
    !c.is_whitespace()
        && !matches!(c as u32,
            0x00ad | 0x034f | 0x0600..=0x0605 | 0x061c | 0x06dd | 0x070f | 0x0890..=0x0891 | 0x08e2
            | 0x115f..=0x1160 | 0x17b4..=0x17b5 | 0x180b..=0x180f
            | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x206f
            | 0x2800 | 0x3164 | 0xfe00..=0xfe0f | 0xfeff | 0xffa0 | 0xfff0..=0xfffb
            | 0x110bd | 0x110cd | 0x13430..=0x1343f | 0x1bca0..=0x1bca3
            | 0x1d173..=0x1d17a | 0xe0000..=0xe0fff
        )
}

// Both recognizing an existing copy and creating a new one must use the
// same character boundary and trimming rules. Numbered suffixes are ASCII.
fn copy_prefix(name: &str, suffix_len: usize) -> &str {
    let limit = MAX_NAME_CHARS - suffix_len;
    // A long run of invisible characters can push all visible text past
    // the cutoff. Skip it only in that case, leaving emoji sequences intact.
    let name = if name.chars().take(limit).any(is_visible_name_char) {
        name
    } else {
        name.trim_start_matches(|c| !is_visible_name_char(c))
    };
    let end = name.char_indices().nth(limit).map_or(name.len(), |(i, _)| i);
    name[..end].trim_end_matches(|c: char| c.is_whitespace() || c == '\u{200d}')
}

impl TemplateLibrary {
    pub fn entries(&self) -> &[NamedTemplate] {
        &self.entries
    }

    pub fn is_full(&self) -> bool {
        self.entries.len() >= MAX_TEMPLATES
    }

    pub fn sort_order(&self) -> TemplateSort {
        self.sort_order
    }

    pub fn set_sort_order(&mut self, order: TemplateSort) {
        self.sort_order = order;
    }

    /// Pinned first, then the selected order. Stable ties keep file order.
    /// Only sort indices so actions still address the original slots.
    pub fn menu_indices(&self) -> Vec<usize> {
        let mut indices: Vec<_> = (0..self.entries.len()).collect();
        match self.sort_order {
            TemplateSort::Recent | TemplateSort::MostUsed => indices.sort_by_key(|&i| {
                let meta = self.metadata.get(i).copied().unwrap_or_default();
                let count = if self.sort_order == TemplateSort::MostUsed { meta.use_count } else { 0 };
                (!meta.pinned, Reverse(count), Reverse(meta.last_used))
            }),
            TemplateSort::Name => {
                indices.sort_by_cached_key(|&i| (!self.is_pinned(i), self.entries[i].name.to_lowercase()));
            }
        }
        indices
    }

    /// Available tools follow toolbar order, independent of search, pins and sorting.
    pub fn menu_tools(&self) -> Vec<Tool> {
        Tool::ALL.into_iter().filter(|&tool| self.entries.iter().any(|entry| entry.template.tool() == tool)).collect()
    }

    pub fn menu_groups(&self, query: &str) -> TemplateMenuGroups {
        self.menu_groups_for_tool(query, None)
    }

    /// Match the saved name and optional tool without renumbering source slots.
    pub fn menu_groups_for_tool(&self, query: &str, tool: Option<Tool>) -> TemplateMenuGroups {
        let query = query.trim().to_lowercase();
        let (pinned, unpinned) = self
            .menu_indices()
            .into_iter()
            .filter(|&i| tool.map_or(true, |t| self.entries[i].template.tool() == t))
            .filter(|&i| query.is_empty() || self.entries[i].name.to_lowercase().contains(&query))
            .partition(|&i| self.is_pinned(i));
        TemplateMenuGroups { pinned, unpinned }
    }

    pub fn is_pinned(&self, index: usize) -> bool {
        self.metadata.get(index).is_some_and(|metadata| metadata.pinned)
    }

    pub fn use_count(&self, index: usize) -> u64 {
        self.metadata.get(index).map_or(0, |metadata| metadata.use_count)
    }

    pub fn toggle_pinned(&mut self, index: usize) -> bool {
        let Some(metadata) = self.metadata.get_mut(index) else { return false };
        metadata.pinned = !metadata.pinned;
        true
    }

    /// Count each application, even if two uses share a timestamp.
    pub fn mark_used_at(&mut self, index: usize, timestamp: u64) -> bool {
        let Some(metadata) = self.metadata.get_mut(index) else { return false };
        metadata.use_count = metadata.use_count.saturating_add(1);
        metadata.last_used = Some(timestamp);
        true
    }

    pub fn mark_used(&mut self, index: usize) -> bool {
        let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let timestamp = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        self.mark_used_at(index, timestamp)
    }

    /// Return the stored spelling of a conflicting name, including entries
    /// hidden by search. A rename may change its own capitalization.
    pub fn conflicting_name(&self, name: &str, except: Option<usize>) -> Option<&str> {
        let key = name.trim().to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .find(|(i, entry)| Some(*i) != except && entry.name.to_lowercase() == key)
            .map(|(_, entry)| entry.name.as_str())
    }

    fn name_available(&self, name: &str, except: Option<usize>) -> bool {
        if !name.chars().any(is_visible_name_char)
            || name.chars().count() > MAX_NAME_CHARS
            || name.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            return false;
        }
        self.conflicting_name(name, except).is_none()
    }

    fn add_stored(&mut self, entry: StoredEntry) -> bool {
        let StoredEntry::Named { name, template, pinned, last_used, use_count } = entry else { return false };
        let Some(template) = AnnotationTemplate::from_config(template) else { return false };
        self.add_with_metadata(&name, template, TemplateMetadata { pinned, last_used, use_count })
    }

    fn add_with_metadata(&mut self, name: &str, template: AnnotationTemplate, metadata: TemplateMetadata) -> bool {
        let name = name.trim();
        if self.is_full() || !template.is_valid() || !self.name_available(name, None) {
            return false;
        }
        self.entries.push(NamedTemplate { name: name.to_owned(), template });
        self.metadata.push(metadata);
        true
    }

    /// Trim surrounding whitespace and reject duplicate names without replacing a slot.
    pub fn add(&mut self, name: &str, template: AnnotationTemplate) -> bool {
        self.add_with_metadata(name, template, TemplateMetadata::default())
    }

    fn has_copy_base(&self, index: usize, stem: &str, suffix_len: usize) -> bool {
        let key = stem.to_lowercase();
        self.entries.iter().enumerate().any(|(i, entry)| {
            if i == index {
                return false;
            }
            if copy_prefix(&entry.name, suffix_len).to_lowercase() == key {
                return true;
            }
            // A case-only rename can move the cutoff (e.g. İ lowercases to
            // two characters). Retry with the spelling preserved by the copy.
            // The remaining text must still disappear under the usual trim.
            entry
                .name
                .to_lowercase()
                .strip_prefix(&key)
                .is_some_and(|tail| copy_prefix(&format!("{stem}{tail}"), suffix_len) == stem)
        })
    }

    /// Append a copy without changing the original or the active editor style.
    pub fn duplicate(&mut self, index: usize) -> bool {
        if self.is_full() {
            return false;
        }
        let Some(source) = self.entries.get(index) else { return false };
        let template = source.template;
        // Keep numbered copies in the same series while the base name exists.
        // Leave unrelated names such as "Review (2026)" alone.
        let mut base = source.name.as_str();
        if let Some((stem, suffix)) = base.strip_suffix(')').and_then(|s| s.rsplit_once(" (")) {
            if (2..=MAX_TEMPLATES + 1).any(|n| suffix == n.to_string())
                && self.has_copy_base(index, stem, base.len() - stem.len())
            {
                base = stem;
            }
        }
        let name = base.to_owned();
        // Try more distinct suffixes than there are occupied slots. A long
        // source name can itself equal one of the truncated candidates.
        for number in 2..=MAX_TEMPLATES + 1 {
            let suffix = format!(" ({number})");
            let prefix = copy_prefix(&name, suffix.len());
            if self.add(&format!("{prefix}{suffix}"), template) {
                return true;
            }
        }
        false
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
        if !template.is_valid() {
            return false;
        }
        let Some(entry) = self.entries.get_mut(index) else { return false };
        entry.template = template;
        true
    }

    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.entries.len() {
            return false;
        }
        self.entries.remove(index);
        self.metadata.remove(index);
        true
    }

    /// Keep the first MAX_TEMPLATES valid, uniquely named entries in file order.
    /// A missing file is empty. A broken envelope or legacy slot is an error.
    /// Filtering and legacy migration only reach disk on a successful edit.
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
        let mut library = Self::default();
        match serde_json::from_slice(&bytes).map_err(|_| invalid())? {
            StoredTemplates::Library { entries, sort_order } => {
                library.sort_order = sort_order;
                for entry in entries {
                    library.add_stored(entry);
                    if library.is_full() {
                        break;
                    }
                }
            }
            StoredTemplates::Legacy(value) => {
                let template = AnnotationTemplate::from_config(value).ok_or_else(invalid)?;
                if !library.add(legacy_name, template) {
                    return Err(invalid());
                }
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

    /// Import an exported library into a snapshot. Existing entries win on a
    /// case-insensitive name match, and every rejected source row is counted.
    /// Keep the receiving library's menu preference. Never write the settings file.
    pub fn import_json(&self, path: &Path) -> io::Result<(Self, TemplateImportReport)> {
        let bytes = read_template_bytes(path)?;
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid annotation template export");
        let StoredTemplates::Library { entries, .. } = serde_json::from_slice(&bytes).map_err(|_| invalid())? else {
            return Err(invalid());
        };
        let mut imported = self.clone();
        let mut report = TemplateImportReport::default();
        for entry in entries {
            if imported.add_stored(entry) {
                report.imported += 1;
            } else {
                report.skipped += 1;
            }
        }
        Ok((imported, report))
    }

    /// Export the complete personal library to a user-selected JSON file.
    /// Unlike settings storage, an empty library is still a valid export.
    pub fn export_json(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec(self)?;
        write_template_bytes(path, &bytes)
    }

    /// An empty library still needs a file for a non-default sort preference.
    pub fn store(&self, path: &Path) -> io::Result<()> {
        if self.entries.is_empty() && self.sort_order == TemplateSort::default() {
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
        write_template_bytes(path, &bytes)
    }
}

fn read_template_bytes(path: &Path) -> io::Result<Vec<u8>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid annotation templates");
    let meta = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(invalid()),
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
    Ok(bytes)
}

fn write_template_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "annotation templates too large"));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    // Never truncate a pre-existing file. Only clean up a temp file we created.
    let mut file = fs::File::create_new(&tmp)?;
    let result = file.write_all(bytes);
    drop(file);
    let result = result.and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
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
    fn saved_tools_reload_with_their_own_sizes_colors_and_options() {
        let path = std::env::temp_dir().join(format!("template-tools-{}.json", std::process::id()));
        let mut ed = editor();
        ed.set_options(ToolOptions {
            curved_arrow: true,
            rounded_rect: true,
            text_background: true,
            ..Default::default()
        });
        ed.set_fill(Fill::Translucent);
        ed.set_heads(ArrowHeads::Both);
        ed.set_dash(Dash::Dotted);
        let mut saved = TemplateLibrary::default();
        for (i, tool) in Tool::ALL.into_iter().filter(|t| t.uses_color()).enumerate() {
            ed.set_tool(tool);
            ed.set_width(StrokeWidth::ALL[i % StrokeWidth::ALL.len()]);
            ed.set_color(Rgb8::new(i as u8, 64, 128));
            ed.set_opacity(OPACITY_MIN + i as u8);
            assert!(saved.add(&format!("Style {i}"), ed.annotation_template().unwrap()));
        }
        saved.store(&path).unwrap();
        let loaded = TemplateLibrary::load(&path, "Legacy").unwrap();
        assert_eq!(loaded, saved);
        let mut other = editor();
        for entry in loaded.entries() {
            assert_eq!(other.use_template(entry.template), Effect::Redraw);
            assert_eq!(other.annotation_template(), Some(entry.template));
        }
        assert!(other.document().is_empty());
        assert!(!other.document().history().can_undo());
        fs::remove_file(path).unwrap();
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
        ed.set_color(Rgb8::new(23, 48, 135));
        ed.set_width(StrokeWidth::Thick);
        ed.set_opacity(65);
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
        assert_eq!(other.style().color, Rgb8::new(23, 48, 135));
        assert_eq!(other.style().width.font_size(), 34.0);
        assert_eq!(other.style().opacity, 65);
        assert_eq!(other.annotation_template(), Some(saved));
        other.commit_text(None, Point::new(20.0, 30.0), "new label", Size::new(90.0, 40.0));
        let mark = &other.document().items()[0];
        assert_eq!(mark.style.width.font_size(), saved.size_points());
        assert_eq!(mark.style.opacity, saved.opacity());
        assert!(matches!(mark.shape, Shape::Text { background: true, .. }));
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
        assert_eq!(library.sort_order(), TemplateSort::Recent);
        assert_eq!(library.entries()[0].name, "我的範本");
        assert_eq!(library.entries()[0].template, AnnotationTemplate::red_arrow());
        assert_eq!(library.menu_groups("範本"), TemplateMenuGroups { pinned: vec![], unpinned: vec![0] });
        assert!(library.menu_groups("arrow").is_empty());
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
    fn duplicate_preserves_custom_styles_for_all_tools_and_resets_metadata() {
        let mut ed = editor();
        ed.set_options(ToolOptions {
            curved_arrow: true,
            rounded_rect: true,
            text_background: true,
            ..Default::default()
        });
        ed.set_fill(Fill::Solid);
        ed.set_heads(ArrowHeads::Both);
        ed.set_dash(Dash::Dotted);
        ed.set_width(StrokeWidth::Thick);
        ed.set_opacity(57);
        for tool in Tool::ALL {
            if !tool.uses_color() {
                continue;
            }
            ed.set_tool(tool);
            let style = ed.annotation_template().unwrap();
            let mut saved = TemplateLibrary::default();
            assert!(saved.add("Ink", style));
            assert!(saved.toggle_pinned(0));
            assert!(saved.mark_used_at(0, 10));
            assert!(saved.mark_used_at(0, 20));
            assert!(saved.duplicate(0));
            assert_eq!(saved.entries()[0], NamedTemplate { name: "Ink".into(), template: style });
            assert_eq!(saved.metadata[0], TemplateMetadata { pinned: true, last_used: Some(20), use_count: 2 });
            assert_eq!(saved.entries()[1], NamedTemplate { name: "Ink (2)".into(), template: style });
            assert_eq!(saved.entries()[1].template.tool(), tool);
            assert_eq!(saved.metadata[1], TemplateMetadata { pinned: false, last_used: None, use_count: 0 });
        }
    }

    #[test]
    fn duplicate_appends_the_requested_style_with_the_first_free_number() {
        let mut library = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        let rect = AnnotationTemplate::blue_box();
        assert!(!library.duplicate(0));
        assert!(library.add("review (2)", rect));
        assert!(library.add("Review", arrow));
        assert!(library.add("Review (4)", rect));
        let original = library.clone();
        assert!(!library.duplicate(3));
        assert_eq!(library, original);
        assert!(library.duplicate(1));
        assert!(library.duplicate(1));
        assert_eq!(&library.entries()[..3], original.entries());
        assert_eq!(library.entries()[3], NamedTemplate { name: "Review (3)".into(), template: arrow });
        assert_eq!(library.entries()[4], NamedTemplate { name: "Review (5)".into(), template: arrow });
        assert!(library.rename(3, "Independent"));
        assert!(library.replace(3, rect));
        assert_eq!(library.entries()[1], original.entries()[1]);
        assert!(library.duplicate(1));
        assert_eq!(library.entries()[5].name, "Review (3)");
    }

    #[test]
    fn duplicating_a_numbered_copy_continues_the_series_with_its_own_style() {
        let mut library = TemplateLibrary::default();
        let original = AnnotationTemplate::red_arrow();
        let edited = AnnotationTemplate::blue_box();
        assert!(library.add("Review", original));
        assert!(library.duplicate(0));
        assert_eq!(library.entries()[1].name, "Review (2)");
        assert!(library.replace(1, edited));
        assert!(library.duplicate(1));
        assert_eq!(library.entries()[2], NamedTemplate { name: "Review (3)".into(), template: edited });
        assert_eq!(library.entries()[0].template, original);
        assert!(library.add("Review (2026)", original));
        assert!(library.duplicate(3));
        assert_eq!(library.entries()[4].name, "Review (2026) (2)");
    }

    #[test]
    fn duplicating_after_changing_the_base_case_keeps_the_copy_spelling() {
        let mut library = TemplateLibrary::default();
        assert!(library.add("Review", AnnotationTemplate::red_arrow()));
        assert!(library.duplicate(0));
        assert!(library.rename(0, "REVIEW"));
        assert!(library.duplicate(1));
        assert_eq!(library.entries()[2].name, "Review (3)");
    }

    #[test]
    fn duplicating_after_changing_the_copy_case_uses_its_new_spelling() {
        let cases = [("Review", "review (2)", "review (3)"), ("RÉSUMÉ", "résumé (2)", "résumé (3)")];
        for (base, renamed, expected) in cases {
            let mut library = TemplateLibrary::default();
            assert!(library.add(base, AnnotationTemplate::red_arrow()));
            assert!(library.duplicate(0));
            assert!(library.rename(1, renamed));
            assert!(library.duplicate(1));
            assert_eq!(library.entries()[2].name, expected);
        }
    }

    #[test]
    fn duplicating_after_a_case_change_that_expands_the_base_keeps_the_series() {
        // Each dotted capital I lowercases to two characters, moving the
        // original past the 28-character cutoff for a numbered copy.
        let stem = format!("İİİ{}", "A".repeat(23));
        for tail in ["", "  x"] {
            let base = format!("{stem}{tail}");
            let mut library = TemplateLibrary::default();
            assert!(library.add(&base, AnnotationTemplate::red_arrow()));
            assert!(library.duplicate(0));
            assert_eq!(library.entries()[1].name, format!("{stem} (2)"));
            assert!(library.rename(0, &base.to_lowercase()));
            assert!(library.duplicate(1));
            assert_eq!(library.entries()[2].name, format!("{stem} (3)"));
        }
    }

    #[test]
    fn trimmed_copy_keeps_its_series_when_a_case_change_shortens_the_base() {
        let letters = "A".repeat(24);
        let stem = format!("i\u{307}{letters}");
        let mut library = TemplateLibrary::default();
        assert!(library.add(&format!("{stem}  zz"), AnnotationTemplate::blue_box()));
        assert!(library.duplicate(0));
        assert_eq!(library.entries()[1].name, format!("{stem} (2)"));
        assert!(library.rename(0, &format!("İ{letters}  zz")));
        assert!(library.duplicate(1));
        assert_eq!(library.entries()[2].name, format!("{stem} (3)"));
    }

    #[test]
    fn a_longer_name_with_the_same_prefix_is_not_a_copy_base() {
        let mut library = TemplateLibrary::default();
        assert!(library.add("REVIEW notes", AnnotationTemplate::red_arrow()));
        assert!(library.add("Review (2)", AnnotationTemplate::blue_box()));
        assert!(library.duplicate(1));
        assert_eq!(library.entries()[2].name, "Review (2) (2)");
    }

    #[test]
    fn duplicating_a_trimmed_copy_continues_the_numbering_after_reload() {
        let path = std::env::temp_dir().join(format!("template-trimmed-copy-{}.json", std::process::id()));
        let original = AnnotationTemplate::red_arrow();
        let edited = AnnotationTemplate::blue_box();
        let prefix = "图".repeat(26);
        for gap in ["  ", "\u{3000}\u{3000}", " \u{200d}"] {
            let name = format!("{prefix}{gap}标注样式");
            let mut library = TemplateLibrary::default();
            assert!(library.add(&name, original));
            assert!(library.duplicate(0));
            assert_eq!(library.entries()[1].name, format!("{prefix} (2)"));
            assert!(library.replace(1, edited));
            library.store(&path).unwrap();

            let mut saved = TemplateLibrary::load(&path, "Legacy").unwrap();
            assert!(saved.duplicate(1));
            assert_eq!(&saved.entries()[..2], library.entries());
            assert_eq!(saved.entries()[2], NamedTemplate { name: format!("{prefix} (3)"), template: edited });
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn shortened_copies_keep_visible_text_beyond_an_invisible_prefix() {
        for (filler, text) in [("\u{200d}", "Note"), ("\u{200b}", "👩‍💻"), ("\u{fe0f}", "审阅")] {
            let name = format!("{}{text}", filler.repeat(28));
            let mut library = TemplateLibrary::default();
            assert!(library.add(&name, AnnotationTemplate::blue_box()));
            assert!(library.duplicate(0));
            assert!(library.duplicate(1));
            assert_eq!(library.entries()[0].name, name);
            assert_eq!(library.entries()[1].name, format!("{text} (2)"));
            assert_eq!(library.entries()[2].name, format!("{text} (3)"));
        }
    }

    #[test]
    fn duplicate_reserves_space_for_the_suffix_and_reloads_a_full_library() {
        let path = std::env::temp_dir().join(format!("template-copies-{}.json", std::process::id()));
        let style = AnnotationTemplate::yellow_highlighter();
        let prefix = "🟡文".repeat(14);
        let mut library = TemplateLibrary::default();
        assert!(library.add(&format!("{prefix}画笔样式"), style));
        for n in 2..=MAX_TEMPLATES {
            assert!(library.duplicate(0));
            let copy = &library.entries()[n - 1];
            assert_eq!(copy.name, format!("{prefix} ({n})"));
            assert_eq!(copy.name.chars().count(), MAX_NAME_CHARS);
            assert_eq!(copy.template, style);
        }
        assert!(library.is_full());
        library.store(&path).unwrap();
        let saved = TemplateLibrary::load(&path, "Legacy").unwrap();
        assert_eq!(saved, library);
        assert!(!library.duplicate(1));
        assert_eq!(library, saved);
        assert!(library.remove(0));
        assert!(library.duplicate(0));
        assert_eq!(library.entries().last().unwrap().name, format!("{prefix} (9)"));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn duplicating_a_legacy_slot_preserves_emoji_and_migrates_only_on_save() {
        let path = std::env::temp_dir().join(format!("template-duplicate-legacy-{}.json", std::process::id()));
        let style = AnnotationTemplate::blue_box();
        let bytes = serde_json::to_vec(&style).unwrap();
        fs::write(&path, &bytes).unwrap();
        let mut library = TemplateLibrary::load(&path, "👩‍💻").unwrap();
        assert!(library.duplicate(0));
        assert_eq!(library.entries()[1], NamedTemplate { name: "👩‍💻 (2)".into(), template: style });
        assert_eq!(fs::read(&path).unwrap(), bytes);
        library.store(&path).unwrap();
        assert_eq!(TemplateLibrary::load(&path, "Other").unwrap(), library);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn template_size_matches_the_active_tool_at_each_width() {
        let mut ed = editor();
        for width in StrokeWidth::ALL {
            ed.set_width(width);
            for (tool, points) in [
                (Tool::Text, width.font_size()),
                (Tool::Highlighter, width.highlighter_points()),
                (Tool::Step, width.badge_diameter()),
                (Tool::Arrow, width.points()),
                (Tool::Rect, width.points()),
            ] {
                ed.set_tool(tool);
                assert_eq!(ed.annotation_template().unwrap().size_points(), points);
            }
        }
    }

    #[test]
    fn invalid_slots_do_not_block_a_new_save_or_replace_a_good_style() {
        let path = std::env::temp_dir().join(format!("invalid-slots-{}.json", std::process::id()));
        let mut bad = AnnotationTemplate::blue_box();
        bad.opacity = 0;
        let raw = serde_json::json!({"entries":[false, {}, {"name":"Bad","template":bad}]}).to_string();
        fs::write(&path, &raw).unwrap();
        let mut library = TemplateLibrary::load(&path, "Legacy").unwrap();
        assert!(library.entries().is_empty());
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        assert!(!library.add("Bad", bad));
        assert!(library.add("Review", AnnotationTemplate::red_arrow()));
        assert!(!library.replace(0, bad));
        assert_eq!(library.entries()[0].template, AnnotationTemplate::red_arrow());
        library.store(&path).unwrap();
        assert_eq!(TemplateLibrary::load(&path, "Legacy").unwrap(), library);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn positional_arrays_and_invisible_names_cannot_claim_a_template_slot() {
        use serde_json::json;

        let path = std::env::temp_dir().join(format!("template-format-{}.json", std::process::id()));
        let style = AnnotationTemplate::red_arrow();
        let positional = json!(["pen", [1, 2, 3], "thin", 50]);
        fs::write(&path, positional.to_string()).unwrap();
        assert!(TemplateLibrary::load(&path, "Legacy").is_err());
        let mut bad_kind = serde_json::to_value(style).unwrap();
        bad_kind["kind"] = json!({"text": [true]});
        let input = json!({"entries":[
            ["Review", style],
            {"name":"Review","template":positional},
            {"name":"Review","template":bad_kind},
            {"name":" \u{200b}\u{feff} ","template":style},
            {"name":"Review","template":AnnotationTemplate::blue_box()},
        ]});
        fs::write(&path, input.to_string()).unwrap();
        let saved = TemplateLibrary::load(&path, "Legacy").unwrap();
        assert_eq!(
            saved.entries(),
            &[NamedTemplate { name: "Review".into(), template: AnnotationTemplate::blue_box() }]
        );
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn names_need_a_visible_character_on_add_rename_and_load() {
        use serde_json::json;

        let path = std::env::temp_dir().join(format!("template-names-{}.json", std::process::id()));
        let style = AnnotationTemplate::red_arrow();
        let mut library = TemplateLibrary::default();
        assert!(library.add("Review", style));
        let mut entries = Vec::new();
        for name in [
            "\u{200e}",
            "\u{200f}",
            "\u{202e}",
            "\u{2066}",
            "\u{061c}",
            "\u{00ad}",
            "\u{034f}",
            "\u{200b}\u{200c}\u{200d}",
            " \u{202a}\u{202c}\u{2069}\u{feff} ",
            "\u{fe0f}\u{e0100}",
            "\u{13430}\u{1343f}\u{1d173}\u{e007f}",
            "\u{2800}\u{3164}\u{ffa0}",
        ] {
            assert!(!library.add(name, style), "{name:?}");
            assert!(!library.rename(0, name), "{name:?}");
            assert_eq!(library.entries()[0].name, "Review");
            entries.push(json!({"name":name, "template":style}));
        }
        let emoji = "👩‍💻";
        assert!(library.rename(0, emoji));
        assert!(library.add("🏳️‍🌈", style));
        entries.extend(library.entries().iter().map(|e| json!(e)));
        let bytes = serde_json::to_vec(&json!({"entries":entries})).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert_eq!(TemplateLibrary::load(&path, "Legacy").unwrap(), library);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::remove_file(path).unwrap();
    }

    // Use raw JSON throughout. Constructing a Value would erase the duplicate keys.
    #[test]
    fn ambiguous_entries_are_skipped_without_claiming_names_or_stopping_the_list() {
        let path = std::env::temp_dir().join(format!("template-keys-{}.json", std::process::id()));
        let style = r#"{"kind":"pen","color":[1,2,3],"width":"thin","opacity":70}"#;
        let input = r#"{"entries":[
            {"name":"First","template":STYLE},
            {"name":"A","name":"B","template":STYLE},
            {"name":"C","template":null,"template":STYLE},
            {"name":"D","template":{"opacity":0,"kind":"pen","color":[1,2,3],"width":"thin","opaci\u0074y":90}},
            {"name":"E","template":{"kind":{"text":{"background":false,"background":true}},
                                    "color":[1,2,3],"width":"thin","opacity":70}},
            {"name":"F","template":{"kind":{"text":{},"text":{"background":true}},
                                    "color":[1,2,3],"width":"thin","opacity":70}},
            {"name":"D","template":STYLE},
            {"name":"Last","template":STYLE}
        ]}"#
        .replace("STYLE", style);
        fs::write(&path, &input).unwrap();
        let saved = TemplateLibrary::load(&path, "Legacy").unwrap();
        let names: Vec<_> = saved.entries().iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["First", "D", "Last"]);
        assert_eq!(saved.entries()[1].template.opacity(), 70);
        assert_eq!(fs::read_to_string(&path).unwrap(), input);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn duplicate_legacy_or_envelope_fields_are_invalid_data() {
        let path = std::env::temp_dir().join(format!("template-legacy-keys-{}.json", std::process::id()));
        for input in [
            r#"{"kind":"pen","color":[1,2,3],"width":"thin","opacity":0,"opacity":70}"#,
            r#"{"kind":"pen","kind":"pen","color":[1,2,3],"width":"thin","opacity":70}"#,
            r#"{"kind":{"text":{"background":false,"background":true}},"color":[1,2,3],"width":"thin","opacity":70}"#,
            r#"{"entries":[],"entries":[]}"#,
            r#"{"entries":[],"sort_order":"recent","sort_order":"name"}"#,
        ] {
            fs::write(&path, input).unwrap();
            assert_eq!(TemplateLibrary::load(&path, "Legacy").unwrap_err().kind(), io::ErrorKind::InvalidData);
            assert_eq!(fs::read_to_string(&path).unwrap(), input);
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn mixed_entries_keep_the_first_valid_styles_in_order_until_the_limit() {
        use serde_json::json;

        let path = std::env::temp_dir().join(format!("mixed-templates-{}.json", std::process::id()));
        let arrow = AnnotationTemplate::red_arrow();
        let rect = AnnotationTemplate::blue_box();
        let entry = |name: &str, template| json!({"name":name, "template":template});
        let mut entries = vec![
            json!(null),
            json!({"name":"Review"}),
            entry("  Review  ", arrow),
            entry("review", rect),
            entry(" ", arrow),
            entry("bad\nname", arrow),
            entry(&"长".repeat(MAX_NAME_CHARS + 1), arrow),
            json!({"name":"New", "template":rect, "image":"synthetic"}),
        ];
        for (field, value) in [
            ("color", json!([1, 2, 256])),
            ("width", json!("huge")),
            ("kind", json!("unknown")),
            ("opacity", json!(OPACITY_MIN - 1)),
            ("opacity", json!(OPACITY_MAX + 1)),
        ] {
            let mut bad = entry("框", arrow);
            bad["template"][field] = value;
            entries.push(bad);
        }
        entries.push(entry("框", rect));
        entries.extend((2..=MAX_TEMPLATES).map(|i| entry(&i.to_string(), arrow)));
        let bytes = serde_json::to_vec(&json!({"entries":entries})).unwrap();
        fs::write(&path, &bytes).unwrap();
        let mut saved = TemplateLibrary::load(&path, "Legacy").unwrap();
        assert!(saved.is_full());
        assert_eq!(saved.entries()[0], NamedTemplate { name: "Review".into(), template: arrow });
        assert_eq!(saved.entries()[1], NamedTemplate { name: "框".into(), template: rect });
        for i in 2..MAX_TEMPLATES {
            assert_eq!(saved.entries()[i].name, i.to_string());
        }
        assert!(!saved.add("extra", rect));
        assert_eq!(saved.reload_for_edit(&path, "Legacy").unwrap(), saved);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(saved.remove(0));
        assert!(saved.add("extra", rect));
        saved.store(&path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), serde_json::to_vec(&saved).unwrap());
        assert_eq!(TemplateLibrary::load(&path, "Legacy").unwrap(), saved);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn rejects_corrupt_oversized_or_unknown_file_formats() {
        let path = std::env::temp_dir().join(format!("bad-template-{}.json", std::process::id()));
        let t = AnnotationTemplate::blue_box();
        let mut bad = t;
        bad.opacity = 0;
        let entry = |name: &str| serde_json::json!({"name":name,"template":t});
        for input in [
            "{}".to_owned(),
            "broken".to_owned(),
            " ".repeat(4097),
            serde_json::to_string(&bad).unwrap(),
            serde_json::json!({"entries":null}).to_string(),
            serde_json::json!({"entries":entry("A")}).to_string(),
            serde_json::json!({"entries":[entry("OK")], "image":"synthetic"}).to_string(),
        ] {
            fs::write(&path, &input).unwrap();
            assert!(TemplateLibrary::load(&path, "Legacy").is_err(), "{input}");
            assert_eq!(fs::read_to_string(&path).unwrap(), input);
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn export_and_import_round_trip_preserves_all_personal_templates() {
        let dir = std::env::temp_dir().join(format!("template-import-round-trip-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("export.json");
        let mut original = TemplateLibrary::default();
        assert!(original.add("Arrow", AnnotationTemplate::red_arrow()));
        assert!(original.add("框", AnnotationTemplate::blue_box()));
        original.export_json(&path).unwrap();
        let (imported, report) = TemplateLibrary::default().import_json(&path).unwrap();
        assert_eq!(report, TemplateImportReport { imported: 2, skipped: 0 });
        assert_eq!(imported, original);
        let exported: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(exported["entries"].as_array().unwrap().len(), 2);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn import_skips_bad_rows_duplicates_and_entries_beyond_eight() {
        use serde_json::json;

        let path = std::env::temp_dir().join(format!("template-import-rows-{}.json", std::process::id()));
        let style = AnnotationTemplate::red_arrow();
        let mut current = TemplateLibrary::default();
        assert!(current.add("Keep", AnnotationTemplate::blue_box()));
        let mut entries = vec![
            json!({"name":"Keep", "template":style}),
            json!({"name":"New", "template":style}),
            json!({"name":" \u{200b} ", "template":style}),
            json!({"name":"Bad Style", "template":{"kind":"unknown","color":[1,2,3],"width":"thin","opacity":70}}),
        ];
        for i in 0..8 {
            entries.push(json!({"name":format!("Extra {i}"), "template":style}));
        }
        fs::write(&path, serde_json::to_vec(&json!({"entries":entries})).unwrap()).unwrap();
        let (merged, report) = current.import_json(&path).unwrap();
        assert_eq!(report, TemplateImportReport { imported: 7, skipped: 5 });
        assert_eq!(merged.entries().len(), MAX_TEMPLATES);
        assert_eq!(merged.entries()[0].name, "Keep");
        assert_eq!(merged.entries()[1].name, "New");
        assert_eq!(merged.entries()[7].name, "Extra 5");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn malformed_import_leaves_existing_template_file_byte_exact() {
        let dir = std::env::temp_dir().join(format!("template-import-failure-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let existing_path = dir.join(TEMPLATE_FILE);
        let import_path = dir.join("broken.json");
        let mut current = TemplateLibrary::default();
        assert!(current.add("Keep", AnnotationTemplate::yellow_highlighter()));
        current.store(&existing_path).unwrap();
        let before = fs::read(&existing_path).unwrap();
        fs::write(&import_path, br#"{"entries":["#).unwrap();
        assert!(current.import_json(&import_path).is_err());
        assert_eq!(fs::read(&existing_path).unwrap(), before);
        assert_eq!(TemplateLibrary::load(&existing_path, "Legacy").unwrap(), current);
        fs::remove_file(import_path).unwrap();
        fs::remove_file(existing_path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn rename_checks_hidden_names_and_allows_case_changes_at_capacity() {
        let mut library = TemplateLibrary::default();
        for name in ["Résumé {1}", "Other", "Review", "四", "五", "六", "七", "八"] {
            assert!(library.add(name, AnnotationTemplate::red_arrow()));
        }
        assert!(library.is_full());
        let index = library.menu_groups("  VIEW ").only_index().unwrap();
        assert_eq!(index, 2);
        let before = library.clone();
        let conflict = "  RÉSUMÉ {1}\u{3000}";
        assert_eq!(library.conflicting_name(conflict, Some(index)), Some("Résumé {1}"));
        assert!(!library.rename(index, conflict));
        for invalid in ["\u{200b}", "a\nb", &"🖊".repeat(MAX_NAME_CHARS + 1)] {
            assert!(!library.rename(index, invalid));
        }
        assert_eq!(library, before);
        assert_eq!(library.conflicting_name(" review ", None), Some("Review"));
        assert_eq!(library.conflicting_name(" review ", Some(index)), None);
        assert!(library.rename(index, " review "));
        assert_eq!(library.entries()[index].name, "review");
        assert!(library.rename(index, &"🖊".repeat(MAX_NAME_CHARS)));
        assert_eq!(library.menu_groups("🖊").only_index(), Some(index));
    }

    #[test]
    fn rename_reorders_only_by_name_and_preserves_the_source_slot_on_reload() {
        let path = std::env::temp_dir().join(format!("template-rename-{}.json", std::process::id()));
        let mut library = TemplateLibrary::default();
        assert!(library.add("Beta", AnnotationTemplate::red_arrow()));
        assert!(library.add("Alpha", AnnotationTemplate::yellow_highlighter()));
        assert!(library.add("Zulu", AnnotationTemplate::blue_box()));
        for (index, time) in [(0, 10), (2, 20)] {
            assert!(library.toggle_pinned(index));
            assert!(library.mark_used_at(index, time));
        }
        for order in [TemplateSort::Recent, TemplateSort::Name, TemplateSort::MostUsed] {
            let mut renamed = library.clone();
            renamed.set_sort_order(order);
            let before = renamed.clone();
            assert_eq!(renamed.menu_groups("a").only_index(), None);
            assert_eq!(renamed.menu_groups("missing").only_index(), None);
            let index = renamed.menu_groups(" LU ").only_index().unwrap();
            assert_eq!(index, 2);
            assert!(renamed.rename(index, "  A 审阅  "));
            assert!(renamed.menu_groups("LU").is_empty());
            assert_eq!(renamed.menu_groups("审阅"), TemplateMenuGroups { pinned: vec![2], unpinned: vec![] });
            assert_eq!(renamed.menu_groups("a").indices().collect::<Vec<_>>(), [2, 0, 1]);
            if order == TemplateSort::Name {
                assert_eq!(before.menu_indices(), [0, 2, 1]);
            } else {
                assert_eq!(before.menu_indices(), renamed.menu_indices());
            }
            let mut expected = before;
            expected.entries[index].name = "A 审阅".to_owned();
            assert_eq!(renamed, expected);
            renamed.store(&path).unwrap();
            assert_eq!(TemplateLibrary::load(&path, "Legacy").unwrap(), expected);
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn menu_tools_follow_toolbar_order_and_only_include_saved_kinds_once() {
        let mut saved = TemplateLibrary::default();
        assert!(saved.menu_tools().is_empty());
        let mut ed = editor();
        for tool in Tool::ALL.into_iter().rev() {
            ed.set_tool(tool);
            if let Some(template) = ed.annotation_template() {
                assert!(saved.add(&format!("{tool:?}"), template));
            }
        }
        let supported: Vec<_> = Tool::ALL.into_iter().filter(|t| t.uses_color()).collect();
        assert_eq!(saved.menu_tools(), supported);
        for &tool in &supported {
            let index = saved.menu_groups_for_tool("", Some(tool)).only_index().unwrap();
            assert_eq!(saved.entries()[index].template.tool(), tool);
        }
        assert!(saved.replace(0, AnnotationTemplate::red_arrow()));
        assert_eq!(saved.menu_tools(), supported[..supported.len() - 1]);
        assert!(saved.remove(0));
        assert_eq!(saved.menu_tools(), supported[..supported.len() - 1]);
    }

    #[test]
    fn tool_and_name_filters_preserve_both_groups_counts_and_source_slots_in_every_order() {
        let mut saved = TemplateLibrary::default();
        let arrow = AnnotationTemplate::red_arrow();
        let rect = AnnotationTemplate::blue_box();
        for (name, style) in [
            ("QA hidden", rect),
            ("Zulu QA", arrow),
            ("alpha QA", arrow),
            ("Other", arrow),
            ("Beta QA", arrow),
            ("delta qa", arrow),
            ("审阅", rect),
        ] {
            assert!(saved.add(name, style));
        }
        for i in [0, 1, 2, 3] {
            assert!(saved.toggle_pinned(i));
        }
        for (i, time) in [(0, 99), (1, 6), (2, 1), (2, 3), (4, 2), (4, 4), (5, 7)] {
            assert!(saved.mark_used_at(i, time));
        }
        for (order, pinned, unpinned) in [
            (TemplateSort::Recent, [1, 2], [5, 4]),
            (TemplateSort::Name, [2, 1], [4, 5]),
            (TemplateSort::MostUsed, [2, 1], [4, 5]),
        ] {
            saved.set_sort_order(order);
            let before = serde_json::to_vec(&saved).unwrap();
            let groups = saved.menu_groups_for_tool(" qA ", Some(Tool::Arrow));
            assert_eq!(groups.pinned, pinned);
            assert_eq!(groups.unpinned, unpinned);
            assert_eq!(saved.use_count(2), 2);
            assert_eq!(saved.use_count(5), 1);
            assert!(saved.menu_groups_for_tool("审阅", Some(Tool::Arrow)).is_empty());
            assert_eq!(saved.menu_groups_for_tool("审阅", None).only_index(), Some(6));
            assert_eq!(saved.menu_groups_for_tool("  ", Some(Tool::Rect)).indices().collect::<Vec<_>>(), [0, 6]);
            assert_eq!(saved.menu_groups_for_tool("qa", None), saved.menu_groups("qa"));
            assert_eq!(saved.menu_tools(), [Tool::Arrow, Tool::Rect]);
            assert_eq!(serde_json::to_vec(&saved).unwrap(), before);
        }
    }

    #[test]
    fn menu_search_keeps_recency_ties_and_group_boundaries_in_source_indices() {
        let mut library = TemplateLibrary::default();
        assert!(library.menu_groups("").is_empty());
        for name in ["Review A", "Other", "REVIEW B", "Préview", "ReView C", "review D", "Review E", "审阅 Review F"]
        {
            assert!(library.add(name, AnnotationTemplate::red_arrow()));
        }
        for index in [1, 2, 4] {
            assert!(library.toggle_pinned(index));
        }
        for (index, time) in [(1, 100), (2, 10), (4, 20), (5, 90), (6, 90)] {
            assert!(library.mark_used_at(index, time));
        }
        let before = library.clone();
        assert_eq!(
            library.menu_groups("  rEvIeW  "),
            TemplateMenuGroups { pinned: vec![4, 2], unpinned: vec![5, 6, 0, 7] }
        );
        assert_eq!(library.menu_groups(" \t ").indices().collect::<Vec<_>>(), library.menu_indices());
        assert_eq!(library.menu_groups("THE"), TemplateMenuGroups { pinned: vec![1], unpinned: vec![] });
        assert_eq!(library.menu_groups("RÉV"), TemplateMenuGroups { pinned: vec![], unpinned: vec![3] });
        assert_eq!(library.menu_groups("审阅").indices().collect::<Vec<_>>(), vec![7]);
        assert!(library.menu_groups("red arrow").is_empty());
        assert_eq!(library, before);
    }

    #[test]
    fn switching_sort_keeps_pins_search_and_usage_bound_to_source_slots() {
        let mut library = TemplateLibrary::default();
        for name in ["Zebra QA", "Beta QA", "alpha QA", "Other", "delta QA", "Écho QA", "éclair QA"] {
            assert!(library.add(name, AnnotationTemplate::red_arrow()));
        }
        for index in [0, 4] {
            assert!(library.toggle_pinned(index));
        }
        for (index, time) in [(0, 7), (1, 12), (2, 12), (3, 30), (4, 0)] {
            assert!(library.mark_used_at(index, time));
        }
        let original = library.clone();
        assert_eq!(library.sort_order(), TemplateSort::Recent);
        assert_eq!(library.menu_indices(), [0, 4, 3, 1, 2, 5, 6]);
        library.set_sort_order(TemplateSort::Name);
        assert_eq!(library.menu_indices(), [4, 0, 2, 1, 3, 5, 6]);
        let filtered = library.menu_groups(" qA ");
        assert_eq!(filtered, TemplateMenuGroups { pinned: vec![4, 0], unpinned: vec![2, 1, 5, 6] });
        assert_eq!(library.menu_groups("É").unpinned, [5, 6]);
        assert!(library.menu_groups("missing").is_empty());
        assert_eq!(library.entries(), original.entries());
        assert_eq!(library.metadata, original.metadata);

        // Applying a template in name order still updates its recency.
        assert!(library.mark_used_at(filtered.unpinned[1], 50));
        assert_eq!(library.menu_groups("QA"), filtered);
        library.set_sort_order(TemplateSort::Recent);
        assert_eq!(library.menu_indices(), [0, 4, 1, 3, 2, 5, 6]);
    }

    #[test]
    fn equal_lowercase_sort_keys_keep_storage_order_even_with_different_recency() {
        let mut library = TemplateLibrary::default();
        for name in ["beta", "Alpha", "Gamma"] {
            assert!(library.add(name, AnnotationTemplate::red_arrow()));
        }
        // Normal edits reject duplicate names. Synthesize a tie just for the sorter.
        library.entries[2].name = "BETA".into();
        assert!(library.mark_used_at(2, 1));
        library.set_sort_order(TemplateSort::Name);
        assert_eq!(library.menu_indices(), [1, 0, 2]);
    }

    #[test]
    fn sort_preference_round_trips_and_survives_removing_the_last_slot() {
        let dir = std::env::temp_dir().join(format!("template-sort-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join(TEMPLATE_FILE);
        let mut library = TemplateLibrary::default();
        assert!(library.add("Zebra", AnnotationTemplate::red_arrow()));
        assert!(library.add("apple", AnnotationTemplate::blue_box()));
        assert!(library.mark_used_at(0, 99));
        library.set_sort_order(TemplateSort::Name);
        library.store(&path).unwrap();
        let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["sort_order"], "name");
        let loaded = library.reload_for_edit(&path, "Legacy").unwrap();
        assert_eq!(loaded, library);
        assert_eq!(loaded.menu_indices(), [1, 0]);
        let (merged, report) = TemplateLibrary::default().import_json(&path).unwrap();
        assert_eq!(report.imported, 2);
        assert_eq!(merged.sort_order(), TemplateSort::Recent);
        assert_eq!(merged.menu_indices(), [0, 1]);

        library.set_sort_order(TemplateSort::Recent);
        library.store(&path).unwrap();
        let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(raw.get("sort_order").is_none());
        assert_eq!(TemplateLibrary::load(&path, "Legacy").unwrap(), library);
        library.set_sort_order(TemplateSort::Name);
        assert!(library.remove(1));
        assert!(library.remove(0));
        for order in [TemplateSort::Name, TemplateSort::MostUsed] {
            library.set_sort_order(order);
            library.store(&path).unwrap();
            assert_eq!(TemplateLibrary::load(&path, "Legacy").unwrap(), library);
        }
        library.set_sort_order(TemplateSort::Recent);
        library.store(&path).unwrap();
        assert!(!path.exists());
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn filtered_actions_target_original_slots_after_pinning_and_deletion() {
        let mut library = TemplateLibrary::default();
        assert!(library.add("Keep", AnnotationTemplate::yellow_highlighter()));
        assert!(library.add("QA A", AnnotationTemplate::red_arrow()));
        assert!(library.add("QA B", AnnotationTemplate::blue_box()));
        assert!(library.toggle_pinned(2));
        let visible = library.menu_groups("qa");
        let first = visible.indices().next().unwrap();
        assert_eq!(library.entries()[first].template, AnnotationTemplate::blue_box());
        assert!(library.mark_used_at(first, 42));
        assert!(library.toggle_pinned(first));
        assert_eq!(library.menu_groups("qa").unpinned, vec![2, 1]);
        assert!(library.rename(first, "QA renamed"));
        assert!(library.duplicate(first));
        assert_eq!(library.entries()[3].name, "QA renamed (2)");
        assert!(library.remove(visible.indices().nth(1).unwrap()));
        assert_eq!(library.entries()[0].name, "Keep");
        assert_eq!(library.entries()[1].name, "QA renamed");
        assert_eq!(library.menu_groups("qa").unpinned, vec![1, 2]);
    }

    #[test]
    fn usage_counts_every_application_and_stays_with_the_saved_slot() {
        let mut library = TemplateLibrary::default();
        assert!(library.add("Other", AnnotationTemplate::blue_box()));
        assert!(library.add("Review", AnnotationTemplate::red_arrow()));
        assert!(!library.mark_used_at(2, 1));
        assert!(library.mark_used_at(1, 42));
        assert!(library.mark_used_at(1, 42));
        assert!(library.rename(1, "QA"));
        assert!(library.replace(1, AnnotationTemplate::yellow_highlighter()));
        assert!(library.toggle_pinned(1));
        assert!(library.duplicate(1));
        assert!(library.remove(0));
        assert_eq!(library.entries()[0].name, "QA");
        assert_eq!(library.use_count(0), 2);
        assert_eq!(library.metadata[0].last_used, Some(42));
        assert_eq!(library.entries()[1].name, "QA (2)");
        assert_eq!(library.metadata[1], TemplateMetadata::default());
    }

    #[test]
    fn most_used_ranks_each_group_by_count_then_recency_then_storage_order() {
        let mut library = TemplateLibrary::default();
        for name in ["Z QA", "B QA", "Pinned", "A QA", "Other", "Y QA", "X QA", "New"] {
            assert!(library.add(name, AnnotationTemplate::red_arrow()));
        }
        for i in [0, 2, 5, 6] {
            assert!(library.toggle_pinned(i));
        }
        for (i, time) in [(0, 80), (1, 50), (2, 90), (3, 50), (4, 10), (5, 80), (6, 20)] {
            assert!(library.mark_used_at(i, time));
        }
        for i in [4, 4, 6] {
            assert!(library.mark_used_at(i, 30));
        }
        library.set_sort_order(TemplateSort::MostUsed);
        assert_eq!(library.menu_indices(), [6, 2, 0, 5, 4, 1, 3, 7]);
        let matches = library.menu_groups(" qa ");
        assert_eq!(matches, TemplateMenuGroups { pinned: vec![6, 0, 5], unpinned: vec![1, 3] });
        assert!(library.mark_used_at(matches.unpinned[1], 60));
        assert_eq!(library.menu_indices(), [6, 2, 0, 5, 4, 3, 1, 7]);
        library.set_sort_order(TemplateSort::Recent);
        assert_eq!(library.menu_indices(), [2, 0, 5, 6, 3, 1, 4, 7]);
    }

    #[test]
    fn usage_and_sort_round_trip_and_import_preserves_the_local_match() {
        let dir = std::env::temp_dir().join(format!("template-counts-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join(TEMPLATE_FILE);
        let export = dir.join("export.json");
        let mut source = TemplateLibrary::default();
        for name in ["REVIEW", "New"] {
            assert!(source.add(name, AnnotationTemplate::red_arrow()));
        }
        for i in [0, 1, 0, 1, 1] {
            assert!(source.mark_used_at(i, 20));
        }
        source.set_sort_order(TemplateSort::MostUsed);
        source.store(&path).unwrap();
        assert_eq!(TemplateLibrary::load(&path, "Legacy").unwrap(), source);
        source.export_json(&export).unwrap();
        let raw: Value = serde_json::from_slice(&fs::read(&export).unwrap()).unwrap();
        assert_eq!(raw["sort_order"], "most_used");
        assert_eq!(raw["entries"][0]["use_count"], 2);
        assert_eq!(raw["entries"][1]["use_count"], 3);

        let mut local = TemplateLibrary::default();
        assert!(local.add("Review", AnnotationTemplate::blue_box()));
        assert!(local.mark_used_at(0, 10));
        local.set_sort_order(TemplateSort::Name);
        let (merged, report) = local.import_json(&export).unwrap();
        assert_eq!(report, TemplateImportReport { imported: 1, skipped: 1 });
        assert_eq!(merged.sort_order(), TemplateSort::Name);
        assert_eq!(merged.entries()[0], local.entries()[0]);
        assert_eq!(merged.metadata[0], local.metadata[0]);
        assert_eq!(merged.metadata[1], source.metadata[1]);
        merged.store(&path).unwrap();
        assert_eq!(TemplateLibrary::load(&path, "Legacy").unwrap(), merged);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_counts_only_skip_the_bad_row_and_large_counts_never_wrap() {
        let path = std::env::temp_dir().join(format!("template-count-limit-{}.json", std::process::id()));
        let style = AnnotationTemplate::blue_box();
        let data = serde_json::json!({"entries": [
            {"name":"Bad", "template":style, "use_count":-1},
            {"name":"Max", "template":style, "use_count":u64::MAX},
            {"name":"Old", "template":style, "last_used":5}
        ]});
        fs::write(&path, data.to_string()).unwrap();
        let (mut loaded, report) = TemplateLibrary::default().import_json(&path).unwrap();
        assert_eq!(report, TemplateImportReport { imported: 2, skipped: 1 });
        assert_eq!(loaded, TemplateLibrary::load(&path, "Legacy").unwrap());
        assert!(loaded.mark_used_at(0, 90));
        assert!(loaded.mark_used_at(1, 100));
        assert_eq!(loaded.use_count(0), u64::MAX);
        assert_eq!(loaded.metadata[0].last_used, Some(90));
        assert_eq!(loaded.use_count(1), 1);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn pinned_and_recent_templates_sort_stably_and_round_trip_metadata() {
        let dir = std::env::temp_dir().join(format!("template-recency-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("export.json");
        let mut library = TemplateLibrary::default();
        assert!(library.add("Original", AnnotationTemplate::red_arrow()));
        assert!(library.add("Recent", AnnotationTemplate::blue_box()));
        assert!(library.add("Pinned", AnnotationTemplate::yellow_highlighter()));
        assert!(library.mark_used_at(0, 10));
        assert!(library.mark_used_at(1, 30));
        assert!(library.mark_used_at(2, 20));
        assert!(library.toggle_pinned(0));
        assert!(library.toggle_pinned(2));
        assert_eq!(library.menu_indices(), vec![2, 0, 1]);

        library.export_json(&path).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["entries"][0]["pinned"], true);
        assert_eq!(raw["entries"][0]["last_used"], 10);
        let loaded = TemplateLibrary::load(&path, "Legacy").unwrap();
        assert_eq!(loaded, library);
        assert_eq!(loaded.menu_indices(), vec![2, 0, 1]);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn old_json_without_pin_or_usage_fields_loads_and_imports() {
        use serde_json::json;

        let dir = std::env::temp_dir().join(format!("template-old-json-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("old.json");
        let old = json!({
            "entries": [
                {"name": "First", "template": AnnotationTemplate::red_arrow()},
                {"name": "Second", "template": AnnotationTemplate::blue_box()}
            ]
        });
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        let loaded = TemplateLibrary::load(&path, "Legacy").unwrap();
        assert_eq!(loaded.sort_order(), TemplateSort::Recent);
        assert_eq!(loaded.menu_indices(), vec![0, 1]);
        assert!(!loaded.is_pinned(0));
        assert_eq!(loaded.menu_groups(""), TemplateMenuGroups { pinned: vec![], unpinned: vec![0, 1] });
        assert_eq!(loaded.menu_groups("ECON").unpinned, vec![1]);
        let (imported, report) = TemplateLibrary::default().import_json(&path).unwrap();
        assert_eq!(report, TemplateImportReport { imported: 2, skipped: 0 });
        assert_eq!(imported, loaded);
        assert_eq!(imported.menu_groups("second"), loaded.menu_groups("second"));
        assert_eq!(fs::read(&path).unwrap(), serde_json::to_vec(&old).unwrap());

        // A timestamp from an older release cannot tell us how many times it was used.
        let mut previous = old;
        previous["entries"][1]["last_used"] = json!(123);
        previous["entries"][0]["pinned"] = json!(false);
        for (key, order, expected) in [("recent", TemplateSort::Recent, [1, 0]), ("name", TemplateSort::Name, [0, 1])] {
            previous["sort_order"] = json!(key);
            fs::write(&path, serde_json::to_vec(&previous).unwrap()).unwrap();
            let mut loaded = TemplateLibrary::load(&path, "Legacy").unwrap();
            assert_eq!(loaded.sort_order(), order);
            assert_eq!(loaded.menu_indices(), expected);
            assert_eq!(loaded.use_count(1), 0);
            loaded.set_sort_order(TemplateSort::MostUsed);
            assert_eq!(loaded.menu_indices(), [1, 0]);
            assert_eq!(fs::read(&path).unwrap(), serde_json::to_vec(&previous).unwrap());
        }
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
