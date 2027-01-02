//! Saved annotation states share the container's single original PNG. The
//! newest state stays in the ordinary header, including for older readers.
use super::*;
use std::io::{self, Write};

pub const MAX_VERSIONS: usize = 32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VersionHistory {
    number: u64,
    saved_at: u64,
    earlier: Vec<AnnotationVersion>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationVersion {
    pub number: u64,
    /// Absent only for a document saved before version tracking.
    pub saved_at: Option<u64>,
    annotations: Vec<AnnotationDto>,
    crop: Option<RectDto>,
}

impl VersionHistory {
    pub(super) fn validate(&self) -> Result<(), DocError> {
        if self.earlier.len() >= MAX_VERSIONS
            || self.number <= self.earlier.len() as u64
            || self.earlier.iter().enumerate().any(|(i, v)| v.number != self.number - 1 - i as u64)
        {
            return Err(DocError::Invalid("invalid annotation version sequence".into()));
        }
        Ok(())
    }
}

impl AnnotationVersion {
    pub fn layers(&self) -> usize {
        self.annotations.len()
    }

    pub fn hidden_layers(&self) -> usize {
        self.annotations.iter().filter(|a| a.layer.hidden).count()
    }

    pub fn locked_layers(&self) -> usize {
        self.annotations.iter().filter(|a| a.layer.locked).count()
    }

    pub fn strokes(&self) -> usize {
        self.annotations
            .iter()
            .filter(|a| matches!(a.shape, ShapeDto::Pen { .. } | ShapeDto::Highlighter { .. }))
            .count()
    }

    pub fn cropped(&self) -> bool {
        self.crop.is_some()
    }
}

/// Newest first. Decode only the document chosen for comparison.
pub struct Versions {
    image: ImageInfo,
    entries: Vec<AnnotationVersion>,
}

impl Versions {
    pub fn entries(&self) -> &[AnnotationVersion] {
        &self.entries
    }

    pub fn document(&self, index: usize) -> Result<Document, DocError> {
        let entry = self.entries.get(index).ok_or_else(|| DocError::Invalid("unknown version".into()))?;
        self.image.validate()?;
        let items = entry.annotations.iter().cloned().map(Annotation::try_from).collect::<Result<Vec<_>, _>>()?;
        if items.iter().any(|a| a.id == AnnotationId::MAX) {
            return Err(DocError::Invalid("annotation id exhausted".into()));
        }
        Document::from_parts(self.image.size_points(), items, entry.crop.map(Rect::from))
            .ok_or_else(|| DocError::Invalid("duplicate annotation ids".into()))
    }

    /// Only pair stored layers with the original capture they were saved on.
    pub fn read_for(path: &Path, image: ImageInfo, created_at: u64, png: &[u8]) -> Result<Option<Self>, DocError> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(DocError::Io(e.to_string())),
        };
        let (header, original) = LumoraDoc::decode_parts(&bytes)?;
        if header.image != image || header.created_at != created_at || original != png {
            return Err(DocError::Invalid("different original capture".into()));
        }
        Ok(Some(header.into_versions()))
    }
}

impl Header {
    pub fn into_versions(self) -> Versions {
        let (number, saved_at, mut entries) = match self.versions {
            Some(v) => (v.number, Some(v.saved_at), v.earlier),
            None => (1, None, Vec::new()),
        };
        entries.insert(0, AnnotationVersion { number, saved_at, annotations: self.annotations, crop: self.crop });
        Versions { image: self.image, entries }
    }
}

impl LumoraDoc {
    /// Called on the serial document queue. Re-read the last successful save,
    /// including saves from a previous editor session. Never replace an
    /// unreadable document or reuse versions from a different original.
    pub fn save_versioned(self, path: &Path, saved_at: u64) -> Result<(), DocError> {
        self.save_with_limit(path, saved_at, MAX_HEADER_LEN)
    }

    fn save_with_limit(mut self, path: &Path, saved_at: u64, limit: usize) -> Result<(), DocError> {
        if !self.png.starts_with(&PNG_SIGNATURE) {
            return Err(DocError::NotPng);
        }
        self.to_document()?;
        let previous = Versions::read_for(path, self.header.image, self.header.created_at, &self.png)?;
        let mut earlier = previous.map(|v| v.entries).unwrap_or_default();
        let number = earlier
            .first()
            .map_or(0, |v| v.number)
            .checked_add(1)
            .ok_or_else(|| DocError::Invalid("version number exhausted".into()))?;
        earlier.truncate(MAX_VERSIONS - 1);
        self.header.versions = Some(VersionHistory { number, saved_at, earlier: Vec::new() });
        // Always reserve room for the complete newest state. Retain a
        // contiguous suffix of saves within the existing container limit.
        let encoded = |value: &Header| serde_json::to_vec(value).map_err(|e| DocError::Json(e.to_string()));
        let mut budget = encoded(&self.header)?.len();
        if budget > limit {
            return Err(DocError::HeaderTooLarge(budget));
        }
        let history = self.header.versions.as_mut().unwrap();
        for entry in earlier {
            let size = serde_json::to_vec(&entry).map_err(|e| DocError::Json(e.to_string()))?.len();
            budget += size + usize::from(!history.earlier.is_empty());
            if budget > limit {
                break;
            }
            history.earlier.push(entry);
        }
        let json = encoded(&self.header)?;
        // Non-finite coordinates become JSON null. Reject unreadable output
        // before publishing a new head over the last good recovery point.
        parse_header(&json)?;
        write_atomic_with(path, |_, file| {
            file.write_all(&MAGIC)?;
            file.write_all(&(json.len() as u32).to_le_bytes())?;
            file.write_all(&json)?;
            file.write_all(&self.png)
        })
        .map_err(|e| DocError::Io(e.to_string()))
    }
}

#[cfg(test)]
mod tests;
