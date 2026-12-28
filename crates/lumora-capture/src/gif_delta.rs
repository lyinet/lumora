//! Lossless change detection for opaque, tightly packed BGRA screen recordings.
//! ImageIO still handles quantisation and LZW. Reuse its compressed image block
//! verbatim, with a local palette and an offset into the animation's canvas.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl Rect {
    pub fn screen(width: usize, height: usize) -> Option<Self> {
        // Keep the two comparison buffers together below 16 MiB. Larger
        // originals and dimensions not representable in GIF use ImageIO.
        ((1..=65535).contains(&width) && (1..=65535).contains(&height) && width * height <= 1920 * 1080)
            .then_some(Self { x: 0, y: 0, width, height })
    }

    fn rows(self, pixels: &[u8], screen_width: usize) -> impl Iterator<Item = &[u8]> {
        (self.y..self.y + self.height).map(move |y| {
            let start = (y * screen_width + self.x) * 4;
            &pixels[start..start + self.width * 4]
        })
    }

    fn opaque(self, pixels: &[u8], screen_width: usize) -> bool {
        // Reduce whole BGRA words so the compiler can vectorise the scan.
        // The high byte stays 0xff only if every alpha byte is 0xff.
        self.rows(pixels, screen_width).all(|row| {
            let mask = row.chunks_exact(4).fold(u32::MAX, |a, p| a & u32::from_le_bytes(p.try_into().unwrap()));
            mask >> 24 == 255
        })
    }

    /// Both rasters have passed the size check. Compare all four channels so
    /// even a change to just the alpha byte is inside the returned rectangle.
    fn changes(self, before: &[u8], after: &[u8]) -> Option<Self> {
        let stride = self.width * 4;
        let mut left = self.width;
        let mut right = 0;
        let rows = before.chunks_exact(stride).zip(after.chunks_exact(stride));
        let top = rows.clone().position(|(a, b)| a != b)?;
        let bottom = rows.clone().rposition(|(a, b)| a != b).unwrap() + 1;
        for (a, b) in rows.skip(top).take(bottom - top) {
            if left == 0 && right == self.width {
                break;
            }
            // Only search individual bytes when a row extends an edge.
            if a[..left * 4] != b[..left * 4] {
                left = a.iter().zip(b).position(|(p, q)| p != q).unwrap() / 4;
            }
            if a[right * 4..] != b[right * 4..] {
                right = a.iter().zip(b).rposition(|(p, q)| p != q).unwrap() / 4 + 1;
            }
        }
        Some(Self { x: left, y: top, width: right - left, height: bottom - top })
    }
}

fn palette_len(flags: u8) -> usize {
    if flags & 0x80 == 0 {
        0
    } else {
        6 << (flags & 7)
    }
}

// Only accept a single opaque image covering the requested rectangle. Ignore
// ancillary extensions but never search for marker bytes inside LZW data.
fn still(data: &[u8], area: Rect) -> Option<(&[u8], u8, &[u8])> {
    let word = |p: &[u8]| u16::from_le_bytes([p[0], p[1]]) as usize;
    let header = data.get(..13)?;
    if !matches!(&header[..6], b"GIF89a" | b"GIF87a")
        || (word(&header[6..]), word(&header[8..])) != (area.width, area.height)
    {
        return None;
    }
    let mut flags = header[10];
    let mut palette = data.get(13..13 + palette_len(flags))?;
    let mut rest = &data[13 + palette.len()..];
    while rest.first() == Some(&0x21) {
        match *rest.get(1)? {
            0xf9 if *rest.get(2)? == 4 && rest.get(3)? & 1 == 0 => {}
            0xfe | 0xff => {}
            _ => return None,
        }
        rest = skip_blocks(&rest[2..])?;
    }
    let image = rest.get(..10)?;
    if image[..5] != [0x2c, 0, 0, 0, 0] || image[5..9] != header[6..10] {
        return None;
    }
    let interlace = image[9] & 0x40;
    rest = &rest[10..];
    if image[9] & 0x80 != 0 {
        flags = image[9];
        palette = rest.get(..palette_len(flags))?;
        rest = &rest[palette.len()..];
    }
    if palette.is_empty()
        || !(2..=8).contains(rest.first()?)
        || *rest.get(1)? == 0
        || skip_blocks(&rest[1..])? != [0x3b]
    {
        return None;
    }
    Some((palette, interlace | (flags & 7), &rest[..rest.len() - 1]))
}

fn skip_blocks(mut bytes: &[u8]) -> Option<&[u8]> {
    while *bytes.first()? != 0 {
        bytes = bytes.get(1 + bytes[0] as usize..)?;
    }
    Some(&bytes[1..])
}

pub(crate) fn append(
    out: &mut Vec<u8>,
    first: bool,
    area: Option<Rect>,
    delay: u16,
    compress: impl FnOnce(Rect) -> Option<Vec<u8>>,
) -> bool {
    let [lo, hi] = delay.to_le_bytes();
    let Some(area) = area else {
        // Transparent 1x1, using the global palette and LZW codes clear, 0,
        // end. Preserve the frame boundary, including delays up to 65535 cs.
        debug_assert!(!first);
        out.extend_from_slice(&[0x21, 0xf9, 4, 5, lo, hi, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0]);
        return true;
    };
    let Some(bytes) = compress(area) else { return false };
    let Some((palette, flags, lzw)) = still(&bytes, area) else { return false };
    let word = |n: usize| (n as u16).to_le_bytes();
    if first {
        out.extend_from_slice(b"GIF89a");
        out.extend_from_slice(&word(area.width));
        out.extend_from_slice(&word(area.height));
        out.extend_from_slice(&[0xf0 | (flags & 7), 0, 0]);
        out.extend_from_slice(palette);
        out.extend_from_slice(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\0");
    }
    // Disposal 1 leaves the composed canvas in place for the next frame.
    out.extend_from_slice(&[0x21, 0xf9, 4, 4, lo, hi, 0, 0, 0x2c]);
    for n in [area.x, area.y, area.width, area.height] {
        out.extend_from_slice(&word(n));
    }
    if first {
        out.extend_from_slice(&[flags & 0x40]);
    } else {
        out.extend_from_slice(&[0x80 | flags]);
        out.extend_from_slice(palette);
    }
    out.extend_from_slice(lzw);
    true
}

// Two alternating states cover a blinking caret. Keep only small stills
// within this export. The writer supplies the new offset and delay on a hit.
#[derive(Default)]
struct CachedStill {
    width: usize,
    bgra: Vec<u8>,
    gif: Vec<u8>,
}

fn small_still(
    cache: &mut [CachedStill; 2],
    area: Rect,
    pixels: &[u8],
    screen_width: usize,
    compress: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    const MAX_BYTES: usize = 16 * 1024;
    let len = area.width * area.height * 4;
    if len > MAX_BYTES {
        return compress();
    }
    for entry in cache.iter() {
        if entry.width == area.width
            && entry.bgra.len() == len
            && area.rows(pixels, screen_width).eq(entry.bgra.chunks_exact(area.width * 4))
        {
            return Some(entry.gif.clone());
        }
    }
    let bytes = compress()?;
    if bytes.len() <= MAX_BYTES {
        cache.swap(0, 1);
        let entry = &mut cache[0];
        entry.width = area.width;
        entry.bgra.clear();
        entry.bgra.reserve_exact(len);
        for row in area.rows(pixels, screen_width) {
            entry.bgra.extend_from_slice(row);
        }
        entry.gif.clear();
        entry.gif.reserve_exact(bytes.len());
        entry.gif.extend_from_slice(&bytes);
    }
    Some(bytes)
}

/// Try the cropped path only if the first pair saves at least half a frame.
/// Unsupported frames return false. The caller must discard any partial output
/// and retry with ImageIO. Decode, cancellation and file errors are terminal.
pub(crate) fn encode<F, E>(
    delays: &[u32],
    mut load: impl FnMut(usize) -> Result<F, E>,
    pixels: impl Fn(&F) -> Option<(usize, usize, Vec<u8>)>,
    mut compress: impl FnMut(&F, Rect) -> Option<Vec<u8>>,
    mut emit: impl FnMut(usize, &[u8]) -> Result<(), E>,
) -> Result<bool, E> {
    if delays.len() < 3 {
        return Ok(false);
    }
    let first = load(0)?;
    let Some((width, height, mut previous)) = pixels(&first) else { return Ok(false) };
    let Some(screen) = Rect::screen(width, height) else { return Ok(false) };
    let len = width * height * 4;
    if previous.len() != len || !screen.opaque(&previous, width) {
        return Ok(false);
    }
    let mut keyframe = Some(first);
    let mut block = Vec::new();
    let mut cache = Default::default();
    for (i, &delay) in delays.iter().enumerate().skip(1) {
        let frame = load(i)?;
        let Some((w, h, current)) = pixels(&frame) else { return Ok(false) };
        if (w, h) != (width, height) || current.len() != len {
            return Ok(false);
        }
        let area = screen.changes(&previous, &current);
        // Everything outside the bounds is byte-identical to an opaque frame.
        if let Some(r) = area {
            if (keyframe.is_some() && r.width * r.height > width * height / 2) || !r.opaque(&current, width) {
                return Ok(false);
            }
        }
        if let Some(image) = keyframe.take() {
            if !append(&mut block, true, Some(screen), delays[0] as u16, |r| compress(&image, r)) {
                return Ok(false);
            }
            emit(0, &block)?;
        }
        block.clear();
        if !append(&mut block, false, area, delay as u16, |r| {
            small_still(&mut cache, r, &current, width, || compress(&frame, r))
        }) {
            return Ok(false);
        }
        if i + 1 == delays.len() {
            block.push(0x3b);
        }
        emit(i, &block)?;
        previous = current;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    // A black 1x1 with a two-entry global palette.
    const DOT: &[u8] = b"GIF87a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0\x3b";
    // A white 3x2 canvas. Clear before each pixel to keep three-bit codes.
    const CANVAS: &[u8] =
        b"GIF87a\x03\0\x02\0\x80\0\0\xff\xff\xff\0\0\0\x2c\0\0\0\0\x03\0\x02\0\0\x02\x05\x04\x41\x10\x04\x51\0\x3b";

    #[test]
    fn changes_match_pixel_bounds_for_every_small_mask() {
        let screen = Rect::screen(4, 3).unwrap();
        let before = [255; 48];
        for mask in 0..4096 {
            let mut after = before;
            let mut xs = Vec::new();
            let mut ys = Vec::new();
            for i in 0..12 {
                if mask & (1 << i) != 0 {
                    after[4 * i + i % 3] = 0;
                    xs.push(i % 4);
                    ys.push(i / 4);
                }
            }
            let expected = xs.iter().min().map(|&x| {
                let y = *ys.iter().min().unwrap();
                Rect { x, y, width: xs.iter().max().unwrap() + 1 - x, height: ys.iter().max().unwrap() + 1 - y }
            });
            assert_eq!(screen.changes(&before, &after), expected);
        }
    }

    #[test]
    fn still_checks_boundaries_and_preserves_local_palette_and_interlace() {
        let dot = Rect::screen(1, 1).unwrap();
        for len in 0..DOT.len() {
            assert!(still(&DOT[..len], dot).is_none());
        }
        let mut data = DOT.to_vec();
        data.splice(19..19, [0x21, 0xfe, 3, 0x2c, 0x21, 0x3b, 0, 0x21, 0xf9, 4, 0, 0, 0, 0, 0]);
        let packed = data.len() - 7;
        data.splice(packed..=packed, [0xc0, 9, 8, 7, 6, 5, 4]);
        assert_eq!(still(&data, dot), Some((&[9, 8, 7, 6, 5, 4][..], 0x40, &DOT[29..34])));
        data[29] = 1; // marked transparent
        assert!(still(&data, dot).is_none());
        for (offset, value) in [(0, 0), (6, 2), (10, 0), (20, 1), (24, 0), (29, 9), (30, 255), (34, 0)] {
            let mut bad = DOT.to_vec();
            bad[offset] = value;
            assert!(still(&bad, dot).is_none(), "{offset}");
        }
        assert!(still(&[DOT, DOT].concat(), dot).is_none());
    }

    #[test]
    fn repeats_keep_frames_and_delays_without_reencoding() {
        let mut calls = Vec::new();
        let mut blocks = Vec::new();
        let result = encode(
            &[7, 6, 65535, 1],
            Ok::<_, ()>,
            |&i| Some((1, 1, vec![u8::from(i > 1), 0, 0, 255])),
            |&i, _| {
                calls.push(i);
                Some(DOT.to_vec())
            },
            |i, bytes| {
                assert_eq!(blocks.len(), i);
                blocks.push(bytes.to_vec());
                Ok(())
            },
        );
        assert_eq!(result, Ok(true));
        assert_eq!(calls, [0, 2]);
        assert_eq!(blocks.len(), 4);
        assert!(blocks[0].starts_with(b"GIF89a"));
        assert_eq!(&blocks[0][38..46], &[0x21, 0xf9, 4, 4, 7, 0, 0, 0]);
        assert_eq!(&blocks[1][..6], &[0x21, 0xf9, 4, 5, 6, 0]);
        assert_eq!(&blocks[2][..6], &[0x21, 0xf9, 4, 4, 255, 255]);
        assert_eq!(&blocks[3][..6], &[0x21, 0xf9, 4, 5, 1, 0]);
        assert_eq!(blocks[3].last(), Some(&0x3b));
    }

    #[test]
    fn cached_crops_use_the_current_position_and_delay() {
        let mut calls = Vec::new();
        let mut blocks = Vec::new();
        let result = encode(
            &[7, 6, 7, 256, 65535],
            Ok::<_, ()>,
            |&i| {
                let mut pixels = vec![255; 24];
                if i == 1 {
                    pixels[..3].fill(0);
                } else if i == 3 {
                    pixels[20..23].fill(0);
                }
                Some((3, 2, pixels))
            },
            |&i, r| {
                calls.push(i);
                if i == 0 {
                    return Some(CANVAS.to_vec());
                }
                assert_eq!((r.width, r.height), (1, 1));
                let mut data = DOT.to_vec();
                if i == 2 {
                    data[13..16].fill(255);
                }
                Some(data)
            },
            |_, bytes| {
                blocks.push(bytes.to_vec());
                Ok(())
            },
        );
        assert_eq!(result, Ok(true));
        assert_eq!(calls, [0, 1, 2]);
        assert_eq!(blocks.len(), 5);
        for (i, delay, colour) in [(3, 256u16, 0), (4, 65535, 255)] {
            assert_eq!(blocks[i][4..6], delay.to_le_bytes());
            assert_eq!(blocks[i][9..17], [2, 0, 1, 0, 1, 0, 1, 0]);
            assert_eq!(blocks[i][18], colour);
        }
        assert_eq!(blocks[4].last(), Some(&0x3b));
    }

    #[test]
    fn cached_frame_still_propagates_cancellation_before_loading_another_frame() {
        let mut calls = Vec::new();
        let result = encode(
            &[5; 6],
            |i| {
                assert!(i <= 4);
                Ok(i)
            },
            |&i| Some((1, 1, vec![u8::from(i >= 2 && i % 2 == 0), 0, 0, 255])),
            |&i, _| {
                calls.push(i);
                Some(DOT.to_vec())
            },
            |i, _| if i == 4 { Err("cancelled") } else { Ok(()) },
        );
        assert_eq!(result, Err("cancelled"));
        assert_eq!(calls, [0, 2, 3]);
    }

    #[test]
    fn cache_compares_every_row_and_bypasses_large_inputs_and_stills() {
        let mut cache = Default::default();
        let area = Rect { x: 1, y: 0, width: 2, height: 2 };
        let mut pixels = vec![255; 24];
        let mut next = 0;
        let mut compress = || {
            next += 1;
            Some(vec![next])
        };
        assert_eq!(small_still(&mut cache, area, &pixels, 3, &mut compress), Some(vec![1]));
        pixels[12] = 0; // left of crop
        assert_eq!(small_still(&mut cache, area, &pixels, 3, &mut compress), Some(vec![1]));
        pixels[22] = 0; // last colour channel of last pixel
        assert_eq!(small_still(&mut cache, area, &pixels, 3, &mut compress), Some(vec![2]));
        let wide = Rect::screen(4, 1).unwrap();
        assert_eq!(small_still(&mut cache, wide, &[255; 16], 4, &mut compress), Some(vec![3]));
        let large = Rect::screen(4097, 1).unwrap();
        for n in [4, 5] {
            assert_eq!(small_still(&mut cache, large, &[255; 4097 * 4], 4097, &mut compress), Some(vec![n]));
        }
        let dot = Rect::screen(1, 1).unwrap();
        let bytes = small_still(&mut cache, dot, &[255; 4], 1, || Some(vec![0; 16385]));
        assert_eq!(bytes.unwrap().len(), 16385);
        assert_eq!(small_still(&mut cache, dot, &[255; 4], 1, || None), None);
    }

    #[test]
    fn alpha_only_changes_and_invalid_lengths_decline_even_after_repeats() {
        for i in 0..6 {
            let mut transparent = vec![255; 24];
            transparent[4 * i + 3] = 254;
            for bad in [transparent, vec![255; 23], vec![255; 25]] {
                for at in 0..3 {
                    let mut emitted = 0;
                    let result = encode(
                        &[5; 3],
                        Ok::<_, ()>,
                        |&n| Some((3, 2, if n == at { bad.clone() } else { vec![255; 24] })),
                        |_, _| Some(CANVAS.to_vec()),
                        |_, _| {
                            emitted += 1;
                            Ok(())
                        },
                    );
                    assert_eq!(result, Ok(false));
                    assert_eq!(emitted, if at == 2 { 2 } else { 0 });
                }
            }
        }
    }

    #[test]
    fn unsupported_inputs_or_motion_decline_before_compression() {
        for (w, h) in [(0, 1), (1, 0), (65536, 1), (1, usize::MAX), (1920, 1081)] {
            assert!(Rect::screen(w, h).is_none());
        }
        assert!(Rect::screen(1920, 1080).is_some());
        for next in [
            None,
            Some((1, 1, vec![0; 4])),
            Some((1, 1, vec![255; 3])),
            Some((2, 1, vec![255; 8])),
            Some((1, 1, vec![0, 0, 0, 255])),
        ] {
            let result = encode(
                &[5; 3],
                Ok::<_, ()>,
                |&i| if i == 0 { Some((1, 1, vec![255; 4])) } else { next.clone() },
                |_, _| unreachable!(),
                |_, _| unreachable!(),
            );
            assert_eq!(result, Ok(false));
        }
    }

    #[test]
    fn unsupported_late_still_allows_retry_but_errors_are_terminal() {
        let mut emitted = 0;
        let result = encode(
            &[5; 3],
            Ok::<_, ()>,
            |&i| Some((1, 1, vec![u8::from(i == 2), 0, 0, 255])),
            |&i, _| (i == 0).then(|| DOT.to_vec()),
            |_, _| {
                emitted += 1;
                Ok(())
            },
        );
        assert_eq!((result, emitted), (Ok(false), 2));
        let result = encode(
            &[5; 3],
            |_| Err::<(), _>("decode"),
            |_| unreachable!(),
            |_, _| unreachable!(),
            |_, _| unreachable!(),
        );
        assert_eq!(result, Err("decode"));
        let result =
            encode(&[5; 3], Ok, |_| Some((1, 1, vec![255; 4])), |_, _| Some(DOT.to_vec()), |_, _| Err("write"));
        assert_eq!(result, Err("write"));
    }
}
