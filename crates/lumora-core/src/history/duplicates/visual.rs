//! On-demand, local image comparison. No hash is written to history.
use super::{owners, unique, Contents, Files, Group, HistoryItem, Member, Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerceptualHash {
    difference: u64,
    average: u64,
    mean: [u8; 3],
    width: usize,
    height: usize,
    pub(super) sharpness: u64,
}

impl PerceptualHash {
    /// Tightly packed, premultiplied BGRA thumbnail. Composite transparency
    /// on white and pool all pixels, so a lone pixel cannot decide a tile.
    pub fn from_bgra(width: usize, height: usize, pixels: &[u8]) -> Option<Self> {
        let count = width.checked_mul(height)?;
        if width < 9 || height < 8 || count.checked_mul(4)? != pixels.len() {
            return None;
        }
        let mut grid = [0u64; 72];
        let mut square = [0u64; 64];
        let mut sum = [0u64; 3];
        let mut previous_row = vec![0u64; width];
        let mut left = 0;
        let mut energy = 0;
        for (i, pixel) in pixels.chunks_exact(4).enumerate() {
            let x = i % width;
            let y = (i / width) * 8;
            let channel = |c: u8| u64::from(c.saturating_add(255 - pixel[3]));
            let rgb = [channel(pixel[2]), channel(pixel[1]), channel(pixel[0])];
            for (total, value) in sum.iter_mut().zip(rgb) {
                *total += value;
            }
            let luma = (77 * rgb[0] + 150 * rgb[1] + 29 * rgb[2] + 128) >> 8;
            // Mean squared gradients favor crisp edges over gradual transitions
            // in the same layout. File size is unrelated to this measure.
            if x > 0 {
                energy += luma.abs_diff(left).pow(2);
            }
            if i >= width {
                energy += luma.abs_diff(previous_row[x]).pow(2);
            }
            previous_row[x] = luma;
            left = luma;
            // Use exact overlap in integer subpixels. Rounding a boundary
            // pixel into just one bin changes bits under integer scaling.
            for row in y / height..=(y + 7) / height {
                let dy = (y + 8).min((row + 1) * height) - y.max(row * height);
                for (cols, tiles) in [(9, &mut grid[..]), (8, &mut square[..])] {
                    let start = x * cols;
                    for col in start / width..=(start + cols - 1) / width {
                        let dx = (start + cols).min((col + 1) * width) - start.max(col * width);
                        tiles[row * cols + col] += luma * (dx * dy) as u64;
                    }
                }
            }
        }
        // Every tile has the same area, so comparisons need no division.
        let total: u64 = square.iter().sum();
        let mut difference = 0;
        let mut average = 0;
        for (i, &luma) in square.iter().enumerate() {
            let at = i + i / 8;
            difference |= u64::from(grid[at] > grid[at + 1]) << i;
            average |= u64::from(luma * 64 > total) << i;
        }
        let edges = (count - width) + (count - height);
        let sharpness = (u128::from(energy) * 1000 / edges as u128) as u64;
        Some(Self { difference, average, mean: sum.map(|v| (v / count as u64) as u8), width, height, sharpness })
    }

    /// Hamming distances in horizontal gradients (dHash) and brightness
    /// relative to the image mean (aHash), each out of 64 bits.
    pub fn distances(self, other: Self) -> (u32, u32) {
        ((self.difference ^ other.difference).count_ones(), (self.average ^ other.average).count_ones())
    }

    fn similarity(self, other: Self) -> Option<u8> {
        self.similarity_with_limit(other, 6)
    }

    pub(super) fn similarity_with_limit(self, other: Self, limit: u32) -> Option<u8> {
        // Constant images have identical bits regardless of color. Also
        // reject a crop or an unrelated window with a different aspect.
        let a = self.width as u128 * other.height as u128;
        let b = other.width as u128 * self.height as u128;
        if a.abs_diff(b) > a.max(b) / 20 || self.mean.iter().zip(other.mean).any(|(&l, r)| l.abs_diff(r) > 24) {
            return None;
        }
        let (d, a) = self.distances(other);
        (d <= limit && a <= limit).then_some(((128 - d - a) * 100 / 128) as u8)
    }
}

/// Compare every member of a candidate group. Never join A to C solely
/// because each resembles B. Only compact fingerprints survive decoding.
pub fn find_visual(items: &[HistoryItem], mut decode: impl FnMut(&Path) -> Option<PerceptualHash>) -> Vec<Group> {
    let counts = owners(items);
    let mut rows: Vec<_> = items.iter().filter(|item| !item.archived).collect();
    rows.sort_by(|a, b| a.cmp_newest_first(b));
    let mut groups: Vec<(Group, Vec<PerceptualHash>)> = Vec::new();
    for item in rows {
        let Some(files) = Files::read(item) else { continue };
        if !unique(item, &counts) {
            continue;
        }
        let Some(contents) = Contents::read(item, files) else { continue };
        let Some(hash) = decode(&item.path) else { continue };
        let member = Member { item: item.clone(), files, contents: Some(contents) };
        if !member.contents_match() {
            continue;
        }
        let matched = groups.iter_mut().find_map(|(group, hashes)| {
            let score = hashes.iter().try_fold(group.visual_score?, |min, h| Some(min.min(hash.similarity(*h)?)))?;
            Some((group, hashes, score))
        });
        if let Some((group, hashes, score)) = matched {
            group.members.push(member);
            group.visual_score = Some(score);
            hashes.push(hash);
        } else {
            groups.push((
                Group { members: vec![member], similar: true, visual_score: Some(100), evidence: None },
                vec![hash],
            ));
        }
    }
    groups
        .into_iter()
        .filter_map(|(mut group, _)| {
            if group.members.len() < 2 {
                return None;
            }
            group.members.sort_by_key(|m| !m.protected());
            Some(group)
        })
        .collect()
}
