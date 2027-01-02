//! A separate review mode for joint image and OCR evidence. No fingerprints
//! or OCR-derived features are persisted.
use super::{owners, trigrams, unique, Contents, Files, Group, HashSet, HistoryItem, Member, Path, PerceptualHash};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Evidence {
    /// Zero-based position in the final protected-first display order.
    pub sharpest: usize,
    /// Minimum pairwise Dice score. Missing if any member lacks enough text.
    pub ocr: Option<u8>,
    pub identical: bool,
}

struct Candidate {
    member: Member,
    hash: Option<PerceptualHash>,
    grams: HashSet<[char; 3]>,
}

#[derive(Clone, Copy)]
struct Scores {
    visual: u8,
    ocr: Option<u8>,
    identical: bool,
}

impl Scores {
    fn minimum(self, other: Self) -> Self {
        Self {
            visual: self.visual.min(other.visual),
            ocr: self.ocr.zip(other.ocr).map(|(a, b)| a.min(b)),
            identical: self.identical && other.identical,
        }
    }
}

fn dice(a: &HashSet<[char; 3]>, b: &HashSet<[char; 3]>) -> Option<u8> {
    // A single recurring label is weak evidence, even if repeated often.
    if a.len().min(b.len()) < 4 {
        return None;
    }
    Some((200 * a.intersection(b).count() / (a.len() + b.len())) as u8)
}

impl Candidate {
    fn compare(&self, other: &Self) -> Option<Scores> {
        let a = &self.member;
        let b = &other.member;
        if a.files.image.len == b.files.image.len && a.contents?.image == b.contents?.image && a.identical(b) {
            // Manual OCR edits or unavailable thumbnails cannot invalidate
            // actual byte equality. The editable sidecars may still differ.
            return Some(Scores { visual: 100, ocr: dice(&self.grams, &other.grams), identical: true });
        }
        let (left, right) = (self.hash?, other.hash?);
        // Reject unrelated layouts before doing a potentially large set intersection.
        let visual = left.similarity_with_limit(right, 10)?;
        let ocr = dice(&self.grams, &other.grams);
        let limit = match ocr {
            Some(92..) => 10,
            Some(78..) => 6,
            Some(_) => return None,
            None => 3,
        };
        left.similarity_with_limit(right, limit)?;
        Some(Scores { visual, ocr, identical: false })
    }

    fn quality(&self) -> (Option<u64>, u64) {
        let area = self.member.item.dimensions().map_or(0, |(w, h)| u64::from(w) * u64::from(h));
        (self.hash.map(|hash| hash.sharpness), area)
    }
}

/// Always traverse newest first with a path tie-breaker. Compare to every
/// group member so a chain of incremental changes cannot bridge two screens.
pub fn find_cleanup(items: &[HistoryItem], mut decode: impl FnMut(&Path) -> Option<PerceptualHash>) -> Vec<Group> {
    let counts = owners(items);
    let mut rows: Vec<_> = items.iter().filter(|item| !item.archived).collect();
    rows.sort_by(|a, b| a.cmp_newest_first(b));
    let mut groups: Vec<(Vec<Candidate>, Scores)> = Vec::new();
    for item in rows {
        let Some(files) = Files::read(item) else { continue };
        if !unique(item, &counts) {
            continue;
        }
        let Some(contents) = Contents::read(item, files) else { continue };
        let hash = decode(&item.path);
        let member = Member { item: item.clone(), files, contents: Some(contents) };
        if !member.contents_match() || Files::read(item) != Some(files) {
            continue;
        }
        let grams = item.ocr_text.as_deref().map(trigrams).unwrap_or_default();
        let candidate = Candidate { member, hash, grams };
        let matched = groups.iter_mut().find_map(|(members, scores)| {
            let combined = members.iter().try_fold(*scores, |s, m| Some(s.minimum(candidate.compare(m)?)))?;
            *scores = combined;
            Some(members)
        });
        if let Some(group) = matched {
            group.push(candidate);
        } else {
            groups.push((vec![candidate], Scores { visual: 100, ocr: Some(100), identical: true }));
        }
    }
    groups
        .into_iter()
        .filter(|(members, _)| members.len() > 1)
        .map(|(mut candidates, scores)| {
            candidates.sort_by_key(|c| !c.member.protected());
            let sharpest = candidates
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    b.quality().cmp(&a.quality()).then_with(|| a.member.item.cmp_newest_first(&b.member.item))
                })
                .unwrap()
                .0;
            Group {
                members: candidates.into_iter().map(|c| c.member).collect(),
                similar: !scores.identical,
                visual_score: Some(scores.visual),
                evidence: Some(Evidence { sharpest, ocr: scores.ocr, identical: scores.identical }),
            }
        })
        .collect()
}
