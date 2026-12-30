//! Scrolling capture: stitch frames of one screen area, taken while the user
//! scrolls, into one tall image.
//!
//! Pure pixel logic on tightly packed buffers (any 1–4 byte pixel format, as
//! long as every frame uses the same one).
//!
//! ## Matching
//!
//! Each row of a frame is reduced to [`CELLS`] cells: the mean of the pixels
//! in one horizontal slice of the row. Two cells are the same when their
//! means are within [`CELL_TOLERANCE`], which absorbs anti-aliasing,
//! colour-matching and compression noise; real content that moves changes
//! them by far more.
//!
//! Between the last kept frame and a new one:
//!
//! 1. **Fixed bands.** Rows at the top and bottom that are the same in both
//!    frames (a browser toolbar, a fixed nav bar, a sticky input bar at the
//!    bottom) are the header and footer, at most a third of the frame each.
//!    Only the band between them is matched.
//! 2. **Fixed columns.** Cells that did not change down the whole band (a
//!    sidebar next to a scrolling list, a window edge) say nothing about the
//!    shift and are left out, so a fixed sidebar can't veto a scroll.
//! 3. **Shift.** Every vertical shift of the band is scored by the share of
//!    differing cells over the overlapping rows (rows that are blank in both
//!    frames don't count either way); the lowest wins, provided it is at most
//!    [`MATCH_TOLERANCE`], clearly better than not moving, backed by enough
//!    rows with content, and still matches near the edge where new rows join
//!    (a frame torn mid-redraw fails that and is skipped). Shifts of a few
//!    pixels (smooth or momentum scrolling, 2× Retina frames) are found like
//!    any other.
//!
//! ## Scroll hints
//!
//! A frame may come with a [`ScrollHint`]: the scroll-wheel deltas the user
//! made since the previous frame ([`crate::scroll_trigger`]). Summed since
//! the last kept frame and passed through a [`Calibration`] learnt from
//! earlier matches (direction, and how many pixels a point of wheel delta
//! moved the content), it gives a [`HintWindow`]: the expected direction and
//! a range of shifts. That range is searched first and a match there wins
//! (repeating content can line up at several shifts; the hint picks the one
//! the user scrolled). When nothing in it matches, every shift is searched
//! as without a hint; once the calibration is trusted, a *weak* match
//! against the scroll direction is rejected as implausible (one frame at a
//! time, never two in a row, so a wrong hint can't stall a session). Frames
//! without a hint are matched exactly as before.
//!
//! ## Composing
//!
//! The image is the header once, the stitched middle, the footer once. The
//! middle grows downwards *and* upwards: a chat that opens at its newest
//! message is captured by scrolling up. Scrolling back over rows already
//! stitched moves the view without adding anything.
//!
//! Frames that did not scroll never end a session: identical frames and
//! in-place changes (a caret, a hover, an animation) are [`Push::Unchanged`];
//! before the first scroll a frame that changed beyond that becomes the new
//! start ([`Push::Restarted`]); after it, a frame that lines up with nothing
//! is skipped ([`Push::Lost`]) and only [`LOST_LIMIT`] of them in a row give
//! up ([`Push::NoOverlap`]).

use std::fmt;

/// Default cap on the stitched height, in pixels.
pub const MAX_HEIGHT: usize = 20_000;

/// Maximum raw bitmap size accepted for one scrolling-capture result.
///
/// A tall Retina capture can otherwise allocate several hundred megabytes
/// before ImageIO has a chance to report that it cannot encode it. The
/// platform layer uses this check before making the final `CGImage`.
pub const MAX_OUTPUT_BYTES: usize = 512 * 1024 * 1024;

/// Whether a tightly packed output bitmap fits the scrolling-capture budget.
pub fn output_size_fits(width: usize, height: usize, bpp: usize) -> bool {
    fits_budget(width, height, bpp, MAX_OUTPUT_BYTES)
}

fn fits_budget(width: usize, height: usize, bpp: usize, limit: usize) -> bool {
    width.checked_mul(height).and_then(|n| n.checked_mul(bpp)).is_some_and(|n| (1..=limit).contains(&n))
}

/// Consecutive frames that line up with nothing (after scrolling started)
/// before the session gives up with [`Push::NoOverlap`]: about 1.5–5
/// seconds, depending on how fast frames come (wheel-driven or timer).
pub const LOST_LIMIT: usize = 12;

/// Cells per row signature (fewer when the frame is narrower).
pub const CELLS: usize = 64;

/// Largest difference between two cell means (0–255) that still counts as
/// the same: anti-aliasing, colour-space rounding, compression.
pub const CELL_TOLERANCE: u8 = 6;

/// Largest share of differing cells over the overlap for a shift to match
/// (a blinking caret, a moving scrollbar thumb, a small animation).
pub const MATCH_TOLERANCE: f64 = 0.06;

/// Mismatch ratios this close are ranked by informative rows, then distance.
const TIE_EPSILON: f64 = 1e-9;

/// Share of differing cells at no shift below which a frame is unchanged
/// outright.
const UNCHANGED_TOLERANCE: f64 = 0.005;

/// Share of rows that may change in place for a frame that lines up at no
/// shift to still count as "not scrolled". Scrolling moves (nearly) every
/// non-blank row; three quarters of the rows where they were is not a scroll.
const IN_PLACE_TOLERANCE: f64 = 0.25;

/// A column of cells that is the same in this share of the band's rows is
/// fixed (a sidebar) and left out of the match.
const FIXED_COLUMN: f64 = 0.97;

/// Rows with content that must line up for a match, at least.
const MIN_INFO_ROWS: usize = 3;

/// Hints smaller than this many pixels say nothing.
pub const MIN_HINT_PX: f64 = 2.0;

/// The hint window spans `expected × HINT_LOW − HINT_SLACK_LOW` to
/// `expected × HINT_HIGH + HINT_SLACK_HIGH` pixels: apps animate wheel
/// steps (part of a step lands in the next frame) and accelerate them.
pub const HINT_LOW: f64 = 0.5;
pub const HINT_HIGH: f64 = 2.0;
const HINT_SLACK_LOW: f64 = 4.0;
const HINT_SLACK_HIGH: f64 = 16.0;

/// Matches that must agree with the hints' direction before a match against
/// it can be rejected.
pub const TRUSTED_AGREEMENT: usize = 3;

/// Only an opposite-direction match at least this far from a perfect one
/// (share of differing cells) is rejected; clean matches always win.
const REJECT_MISMATCH: f64 = 0.02;

/// Only hints of at least this many pixels (or line-based ones) reject.
const REJECT_MIN_PX: f64 = 16.0;

/// What the scroll events said about one frame: the content's expected
/// shift since the previous frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollHint {
    /// Raw shift in pixels, same sign convention as [`Offset::dy`]
    /// (positive: scrolled down), before calibration. Line-based deltas
    /// (`precise == false`) are in lines and only their sign is used.
    pub dy: f64,
    /// Pixel-precise deltas (trackpad, Magic Mouse).
    pub precise: bool,
}

impl ScrollHint {
    /// From wheel deltas summed since the previous frame, at `scale` pixels
    /// per point. `NSEvent.scrollingDeltaY` is positive when the content
    /// moves down, i.e. when the view moves *up* the page: the opposite of
    /// [`Offset::dy`]. `None` without events or movement.
    pub fn from_wheel(delta: &crate::scroll_trigger::WheelDelta, scale: f64) -> Option<ScrollHint> {
        if delta.events == 0 || delta.delta_y == 0.0 || !delta.delta_y.is_finite() {
            return None;
        }
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let dy = if delta.precise { -delta.delta_y * scale } else { -delta.delta_y };
        Some(ScrollHint { dy, precise: delta.precise })
    }
}

/// What the stitcher has learnt about how hints relate to the shifts found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Calibration {
    /// +1, or −1 when the hints turned out to point the other way.
    pub orientation: f64,
    /// Pixels of shift per pixel of (precise) hint.
    pub gain: f64,
    /// Hinted matches whose direction agreed / disagreed (since the last
    /// flip).
    pub agree: usize,
    pub disagree: usize,
}

impl Default for Calibration {
    fn default() -> Self {
        Calibration { orientation: 1.0, gain: 1.0, agree: 0, disagree: 0 }
    }
}

impl Calibration {
    /// Directions have agreed often enough to reject against them.
    pub fn trusted(&self) -> bool {
        self.agree >= TRUSTED_AGREEMENT && self.agree >= 3 * self.disagree
    }

    /// The calibrated expected shift (pixels; sign only when not precise).
    pub fn expect(&self, hint: &ScrollHint) -> f64 {
        if hint.precise {
            hint.dy * self.orientation * self.gain
        } else {
            hint.dy * self.orientation
        }
    }

    /// Learn from a match `dy` found for a raw `hint`.
    pub fn learn(&mut self, hint: &ScrollHint, dy: isize) {
        if dy == 0 || (hint.precise && hint.dy.abs() < MIN_HINT_PX) {
            return;
        }
        let expected = hint.dy * self.orientation;
        if expected.signum() == (dy as f64).signum() {
            self.agree += 1;
            if hint.precise {
                let ratio = (dy.unsigned_abs() as f64 / hint.dy.abs()).clamp(0.25, 8.0);
                self.gain = (self.gain * 0.7 + ratio * 0.3).clamp(0.25, 8.0);
            }
        } else {
            self.disagree += 1;
            if self.disagree >= 2 && self.disagree > self.agree {
                // The hints point the other way (an inverted device, an app
                // that scrolls against the wheel): flip and start over.
                *self = Calibration { orientation: -self.orientation, ..Calibration::default() };
            }
        }
    }
}

/// The shifts a hint makes likely: `sign × (lo..=hi)` rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HintWindow {
    /// +1 scrolled down, −1 up.
    pub sign: isize,
    pub lo: usize,
    pub hi: usize,
}

impl HintWindow {
    /// The window for a calibrated `expected` shift, with shifts up to
    /// `max_shift` possible. `None` when the hint is too small or the window
    /// lies beyond `max_shift`.
    pub fn new(expected: f64, precise: bool, max_shift: usize) -> Option<HintWindow> {
        if !expected.is_finite() || max_shift == 0 || (precise && expected.abs() < MIN_HINT_PX) || expected == 0.0 {
            return None;
        }
        let sign = if expected > 0.0 { 1 } else { -1 };
        let (lo, hi) = if precise {
            let e = expected.abs();
            let lo = (e * HINT_LOW - HINT_SLACK_LOW).floor().max(1.0) as usize;
            let hi = (e * HINT_HIGH + HINT_SLACK_HIGH).ceil() as usize;
            (lo, hi.min(max_shift))
        } else {
            (1, max_shift)
        };
        (lo <= hi).then_some(HintWindow { sign, lo, hi })
    }

    pub fn contains(&self, dy: isize) -> bool {
        dy.signum() == self.sign && (self.lo..=self.hi).contains(&dy.unsigned_abs())
    }

    /// Search the window from the calibrated shift outwards. The expected
    /// shift is visited first, while later candidates remain available for
    /// tie-breaking and for matches that fail the score checks.
    fn shifts_near(&self, expected: f64) -> HintShifts {
        let center = (expected.abs().round() as usize).clamp(self.lo, self.hi);
        HintShifts { sign: self.sign, center, lo: self.lo, hi: self.hi, radius: 0, side: 0 }
    }
}

struct HintShifts {
    sign: isize,
    center: usize,
    lo: usize,
    hi: usize,
    radius: usize,
    side: u8,
}

impl Iterator for HintShifts {
    type Item = isize;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.radius == 0 {
                self.radius = 1;
                return Some(self.center as isize * self.sign);
            }
            if self.radius > self.center - self.lo && self.radius > self.hi - self.center {
                return None;
            }
            if self.side == 0 {
                self.side = 1;
                if self.radius <= self.center - self.lo {
                    return Some((self.center - self.radius) as isize * self.sign);
                }
            } else {
                self.side = 0;
                let result =
                    (self.radius <= self.hi - self.center).then(|| (self.center + self.radius) as isize * self.sign);
                self.radius += 1;
                if result.is_some() {
                    return result;
                }
            }
        }
    }
}

trait ShiftCandidates {
    fn next_shift(&mut self) -> Option<isize>;

    /// Upper bound for the informative rows of any candidate not visited yet.
    fn max_remaining_overlap(&self, band: usize) -> usize;
}

impl ShiftCandidates for HintShifts {
    fn next_shift(&mut self) -> Option<isize> {
        self.next()
    }

    fn max_remaining_overlap(&self, band: usize) -> usize {
        if self.radius == 0 {
            return band.saturating_sub(self.lo);
        }
        let left_remaining = if self.side == 0 {
            self.radius <= self.center - self.lo
        } else {
            self.radius.checked_add(1).is_some_and(|radius| radius <= self.center - self.lo)
        };
        if left_remaining {
            return band.saturating_sub(self.lo);
        }
        if self.radius <= self.hi - self.center {
            band.saturating_sub(self.center + self.radius)
        } else {
            0
        }
    }
}

struct AllShifts {
    distance: usize,
    max_distance: usize,
    negative: bool,
}

impl AllShifts {
    fn new(max_distance: usize) -> Self {
        Self { distance: 1, max_distance, negative: false }
    }
}

impl ShiftCandidates for AllShifts {
    fn next_shift(&mut self) -> Option<isize> {
        if self.distance > self.max_distance {
            return None;
        }
        let dy = if self.negative { -(self.distance as isize) } else { self.distance as isize };
        if self.negative {
            self.distance += 1;
            self.negative = false;
        } else {
            self.negative = true;
        }
        Some(dy)
    }

    fn max_remaining_overlap(&self, band: usize) -> usize {
        if self.distance > self.max_distance {
            0
        } else {
            band.saturating_sub(self.distance)
        }
    }
}

/// Whether a match `dy` with `mismatch` found by the full search (outside
/// the hint window) is plausible. Rejected only when the calibration is
/// trusted, the hint is clear, the match goes against it and is not clean,
/// and the previous frame was not rejected already.
pub fn plausible(cal: &Calibration, hint: &ScrollHint, dy: isize, mismatch: f64, rejected_last: bool) -> bool {
    if rejected_last || !cal.trusted() || dy == 0 {
        return true;
    }
    let expected = cal.expect(hint);
    let clear = !hint.precise || expected.abs() >= REJECT_MIN_PX;
    let against = expected.signum() != (dy as f64).signum();
    !(clear && against && mismatch > REJECT_MISMATCH)
}

/// How a hint was used for a frame (for logs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintUse {
    /// The match was found inside the hint window.
    Window,
    /// Nothing matched in the window; the full search found this one.
    Outside,
    /// The full search's match went against a trusted hint; rejected.
    Rejected,
    /// The hint gave no window (too small, beyond the frame).
    NoWindow,
}

/// One captured frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    /// Bytes per pixel (1 = grayscale, 4 = RGBA/BGRA).
    pub bpp: usize,
    /// `height` rows of `width * bpp` bytes, no padding.
    pub data: Vec<u8>,
}

impl Frame {
    /// Require nonzero dimensions, 1–4 bytes per pixel and exactly
    /// `width × height × bpp` bytes of tightly packed data.
    pub fn new(width: usize, height: usize, bpp: usize, data: Vec<u8>) -> Option<Frame> {
        let frame = Frame { width, height, bpp, data };
        frame.has_valid_layout().then_some(frame)
    }

    // Fields are public. Recheck before interpreting rows or reusing the
    // caller's allocation as the output bitmap.
    fn has_valid_layout(&self) -> bool {
        (1..=4).contains(&self.bpp)
            && !self.data.is_empty()
            && self.width.checked_mul(self.height).and_then(|n| n.checked_mul(self.bpp)) == Some(self.data.len())
    }

    fn row_bytes(&self) -> usize {
        self.width * self.bpp
    }

    fn rows(&self, from: usize, to: usize) -> &[u8] {
        let n = self.row_bytes();
        &self.data[from * n..to * n]
    }

    /// Once matching is finished, release the overlap before growing the
    /// stitch. At the height cap the footer need not follow the kept rows.
    fn retain_strip(&mut self, from: usize, rows: usize, footer: usize) {
        let rb = self.row_bytes();
        if from != 0 {
            self.data.copy_within(from * rb..(from + rows) * rb, 0);
        }
        if footer != 0 {
            self.data.copy_within((self.height - footer) * rb.., rows * rb);
        }
        self.height = rows + footer;
        self.data.truncate(self.height * rb);
        self.data.shrink_to_fit();
    }
}

/// What [`ScrollStitcher::push`] did with a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Push {
    /// The first frame: the stitch starts with it.
    Started,
    /// Not scrolled: same content as the last kept frame, or changed in
    /// place (a caret, a hover highlight); dropped.
    Unchanged,
    /// Not scrolled yet and the content changed too much to be an in-place
    /// tweak (the window turned active, a page re-rendered): the stitch
    /// starts over from this frame. Never final.
    Restarted,
    /// Scrolled down: this many new rows were added at the bottom.
    Appended(usize),
    /// Scrolled up past the top of the stitch: this many new rows were added
    /// at the top.
    Prepended(usize),
    /// Scrolled within what is already stitched; nothing new.
    Moved,
    /// Added this many rows and reached the height cap: stop.
    Capped(usize),
    /// The requested pixels would exceed the byte budget. Do not export a
    /// truncated image as though the capture had succeeded.
    TooLarge,
    /// After scrolling started, nothing lines up with the last kept frame
    /// (scrolled too fast, a torn frame, the content changed); dropped.
    /// Carries how many frames in a row did this. Not final.
    Lost(usize),
    /// [`LOST_LIMIT`] frames in a row lined up with nothing: stop, keeping
    /// what is stitched.
    NoOverlap,
    /// Dropped because the size, format or buffer length did not match.
    Mismatch,
}

impl Push {
    /// The session should end after this frame.
    pub fn is_final(self) -> bool {
        matches!(self, Push::Capped(_) | Push::TooLarge | Push::NoOverlap)
    }
}

/// Offset between two frames, as found by [`find_offset`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offset {
    /// Rows the content moved up (positive: scrolled down; negative: up).
    pub dy: isize,
    /// Fixed rows at the top of both frames.
    pub header: usize,
    /// Fixed rows at the bottom of both frames.
    pub footer: usize,
}

/// How the last frame was matched, for logs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchInfo {
    /// The shift found (`Some(0)`: not scrolled; `None`: nothing lined up).
    pub dy: Option<isize>,
    /// Fixed rows found at the top and bottom of this pair.
    pub header: usize,
    pub footer: usize,
    /// Cells per row, and how many were left out as fixed columns.
    pub cells: usize,
    pub fixed_cells: usize,
    /// Share of cells that differ with no shift (whole frame).
    pub still: f64,
    /// Share of rows that differ with no shift.
    pub rows_changed: f64,
    /// Share of differing cells at the best shift (`None`: no candidate).
    pub mismatch: Option<f64>,
    /// The best candidate shift, even when it was rejected.
    pub candidate: Option<isize>,
    /// The calibrated hint (pixels) and how it was used; `None`: no hint.
    pub hint: Option<(isize, HintUse)>,
}

impl fmt::Display for MatchInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.dy {
            Some(dy) => write!(f, "dy={dy}")?,
            None => write!(f, "dy=none")?,
        }
        write!(
            f,
            " header={} footer={} fixed_cells={}/{} still={:.3} rows_changed={:.3}",
            self.header, self.footer, self.fixed_cells, self.cells, self.still, self.rows_changed
        )?;
        if let (Some(c), Some(m)) = (self.candidate, self.mismatch) {
            write!(f, " best_shift={c} mismatch={m:.3}")?;
        }
        if let Some((h, u)) = self.hint {
            let how = match u {
                HintUse::Window => "matched in window",
                HintUse::Outside => "matched outside window",
                HintUse::Rejected => "rejected against hint",
                HintUse::NoWindow => "no window",
            };
            write!(f, " hint={h} ({how})")?;
        }
        Ok(())
    }
}

/// Per-frame cell signatures.
#[derive(Debug, Clone)]
struct Sig {
    height: usize,
    cells: usize,
    /// `height × cells` means.
    data: Vec<u8>,
}

// Keep the sum of *all* RGB channels in 16 bits, even for solid white.
const BLOCK_PIXELS: usize = u16::MAX as usize / (3 * u8::MAX as usize);

/// Sum RGB or BGR, skipping alpha.
#[inline(always)]
fn colour_block(cell: &[u8]) -> u32 {
    debug_assert!(cell.len() <= BLOCK_PIXELS * 4 && cell.len() % 4 == 0);
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if let Some(last) = cell.last_chunk::<16>() {
        return colour_sse2(cell, last);
    }
    colour_words(cell)
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
#[inline(always)]
fn colour_sse2(cell: &[u8], last: &[u8; 16]) -> u32 {
    use std::arch::x86_64::*;

    // SAFETY: SSE2 is enabled at compile time. Each unaligned load reads
    // exactly 16 bytes from a full chunk or the final 16 bytes of this cell.
    unsafe {
        let rgb = _mm_set1_epi32(0x00ff_ffff);
        let zero = _mm_setzero_si128();
        // SAD against zero sums the unsigned bytes in two eight-byte
        // halves. Both totals together fit in 16 bits by BLOCK_PIXELS.
        let mut sums = zero;
        let mut chunks = cell.chunks_exact(16);
        for chunk in &mut chunks {
            let pixels = _mm_loadu_si128(chunk.as_ptr().cast());
            sums = _mm_add_epi64(sums, _mm_sad_epu8(_mm_and_si128(pixels, rgb), zero));
        }
        // Align the last load to the end of the cell. Mask out pixels
        // already counted above, as well as alpha.
        if !chunks.remainder().is_empty() {
            let mask = match chunks.remainder().len() {
                4 => _mm_slli_si128::<12>(rgb),
                8 => _mm_slli_si128::<8>(rgb),
                _ => _mm_slli_si128::<4>(rgb),
            };
            let pixels = _mm_loadu_si128(last.as_ptr().cast());
            sums = _mm_add_epi64(sums, _mm_sad_epu8(_mm_and_si128(pixels, mask), zero));
        }
        (_mm_cvtsi128_si32(sums) + _mm_cvtsi128_si32(_mm_srli_si128::<8>(sums))) as u32
    }
}

#[inline(always)]
fn colour_words(cell: &[u8]) -> u32 {
    // Each word holds two pixels. Add green separately so the two
    // accumulations are independent until the final reduction.
    let (mut outer, mut green) = (0u64, 0u64);
    let mut pairs = cell.chunks_exact(8);
    for pair in &mut pairs {
        let word = u64::from_le_bytes(pair.try_into().unwrap());
        outer += word & 0x00ff_00ff_00ff_00ff;
        green += word & 0x0000_ff00_0000_ff00;
    }
    let lanes = outer + (green >> 8);
    // Multiplication by four base-2^16 ones puts the sum in the top
    // lane. No partial sum can carry into its neighbour.
    let mut sum = (lanes.wrapping_mul(0x0001_0001_0001_0001) >> 48) as u32;
    if let [a, b, c, _] = pairs.remainder() {
        sum += u32::from(*a) + u32::from(*b) + u32::from(*c);
    }
    sum
}

// Cover frames up to 2560 px (64 cells) with constant divisors.
// Keep wider cells on the shared loop to bound code size.
const SHORT_CELL_PIXELS: usize = 40;
const _: () = assert!(SHORT_CELL_PIXELS <= BLOCK_PIXELS);

#[inline(always)]
fn colour_mean(cell: &[u8], channels: u32) -> u8 {
    ((colour_block(cell) + channels / 2) / channels) as u8
}

/// A fixed slice length lets the compiler unroll the RGB sum as well as
/// replace division by the constant channel count.
#[inline(always)]
fn uniform_colour_means<const PIXELS: usize>(chunks: std::slice::ChunksExact<'_, u8>) -> Vec<u8> {
    chunks.map(|cell| colour_mean(&cell[..PIXELS * 4], (PIXELS * 3) as u32)).collect()
}

/// Select a constant slice length and divisor once per frame. Keep the
/// shared loop for wider cells to limit the number of specializations.
#[inline(never)]
fn tiled_means(data: &[u8], pixels: usize) -> Vec<u8> {
    let chunks = data.chunks_exact(pixels * 4);
    macro_rules! sizes {
        ($($width:literal),*) => {
            match pixels {
                $($width => uniform_colour_means::<$width>(chunks),)*
                _ => {
                    debug_assert!(pixels > SHORT_CELL_PIXELS);
                    let n = (pixels * 3) as u32;
                    chunks.map(|cell| colour_mean(cell, n)).collect()
                }
            }
        }
    }
    sizes!(
        1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30,
        31, 32, 33, 34, 35, 36, 37, 38, 39, 40
    )
}

/// Uneven cells span either p or p + 1 pixels. Group four consecutive
/// values of p per loop so only five constant lengths and divisors are
/// possible in the inner loop, without a separate loop for every width.
fn short_uneven_means<const MID: usize>(
    data: &mut Vec<u8>,
    rows: std::slice::ChunksExact<'_, u8>,
    bounds: &[(usize, usize, usize)],
) {
    for row in rows {
        data.extend(bounds.iter().map(|&(start, end, _)| {
            let len = end - start;
            let mean = |pixels: usize| {
                debug_assert_eq!(len, pixels * 4);
                colour_mean(&row[start..start + pixels * 4], (pixels * 3) as u32)
            };
            if len < MID * 4 {
                if len == (MID - 1) * 4 {
                    mean(MID - 1)
                } else {
                    mean(MID - 2)
                }
            } else if len == MID * 4 {
                mean(MID)
            } else if len == (MID + 1) * 4 {
                mean(MID + 1)
            } else {
                mean(MID + 2)
            }
        }));
    }
}

impl Sig {
    fn of(f: &Frame) -> Sig {
        let cells = CELLS.min(f.width);
        // Equal-width capture cells tile the entire buffer, including row
        // boundaries. One pass needs neither a bounds table nor wide division.
        let pixels = f.width / cells;
        if f.bpp == 4 && pixels * cells == f.width && pixels <= BLOCK_PIXELS {
            let data = tiled_means(&f.data, pixels);
            return Sig { height: f.height, cells, data };
        }
        let mut bounds = [(0, 0, 0); CELLS];
        let bounds = &mut bounds[..cells];
        for (c, bound) in bounds.iter_mut().enumerate() {
            let (x0, x1) = (c * f.width / cells, (c + 1) * f.width / cells);
            *bound = (x0 * f.bpp, x1 * f.bpp, (x1 - x0) * f.bpp.min(3));
        }
        let mut data = Vec::with_capacity(f.height * cells);
        let rows = f.data.chunks_exact(f.row_bytes());
        // Uneven cells differ by at most one pixel. Check the widest once
        // so ordinary capture widths also use the single-block mean.
        if f.bpp == 4 && f.width <= cells * SHORT_CELL_PIXELS {
            match pixels {
                1..=4 => short_uneven_means::<3>(&mut data, rows, bounds),
                5..=8 => short_uneven_means::<7>(&mut data, rows, bounds),
                9..=12 => short_uneven_means::<11>(&mut data, rows, bounds),
                13..=16 => short_uneven_means::<15>(&mut data, rows, bounds),
                17..=20 => short_uneven_means::<19>(&mut data, rows, bounds),
                21..=24 => short_uneven_means::<23>(&mut data, rows, bounds),
                25..=28 => short_uneven_means::<27>(&mut data, rows, bounds),
                29..=32 => short_uneven_means::<31>(&mut data, rows, bounds),
                33..=36 => short_uneven_means::<35>(&mut data, rows, bounds),
                37..=39 => short_uneven_means::<39>(&mut data, rows, bounds),
                _ => unreachable!("uniform cells already handled"),
            }
        } else if f.bpp == 4 && f.width <= cells * BLOCK_PIXELS {
            for row in rows {
                // Let Vec check spare capacity once per row of known length.
                data.extend(bounds.iter().map(|&(start, end, n)| colour_mean(&row[start..end], n as u32)));
            }
        } else {
            for row in rows {
                for &(start, end, n) in bounds.iter() {
                    let cell = &row[start..end];
                    let sum: u64 = if f.bpp == 4 {
                        cell.chunks(BLOCK_PIXELS * 4).map(|block| u64::from(colour_block(block))).sum()
                    } else {
                        cell.iter().map(|&v| u64::from(v)).sum()
                    };
                    let n = n as u64;
                    data.push(((sum + n / 2) / n) as u8);
                }
            }
        }
        Sig { height: f.height, cells, data }
    }

    fn row(&self, y: usize) -> &[u8] {
        &self.data[y * self.cells..(y + 1) * self.cells]
    }
}

fn same(a: u8, b: u8) -> bool {
    // Keep the absolute difference in byte lanes when vectorizing differences().
    a.max(b) - a.min(b) <= CELL_TOLERANCE
}

fn rows_equal(a: &[u8], b: &[u8]) -> bool {
    a.iter().zip(b).all(|(&x, &y)| same(x, y))
}

fn differences(a: &[u8], b: &[u8]) -> usize {
    // Count in byte lanes: a signature row never has more than CELLS entries.
    const _: () = assert!(CELLS <= u8::MAX as usize);
    usize::from(a.iter().zip(b).map(|(&x, &y)| u8::from(!same(x, y))).sum::<u8>())
}

struct Changes {
    rows: usize,
    cells: usize,
    by_column: [usize; CELLS],
}

/// Count column changes while checking the whole frame for motion. Newly
/// detected fixed bands have no changed cells by definition. Only previously
/// fixed bands can contain changes that must be excluded from column counts.
fn in_place_changes(a: &Sig, b: &Sig, fixed: Option<(usize, usize)>) -> Changes {
    let (header, footer) = fixed.unwrap_or_default();
    let band = header..a.height - footer;
    let mut changes = Changes { rows: 0, cells: 0, by_column: [0; CELLS] };
    // A byte can count a batch of 255 rows exactly. Widen before the next
    // batch so even a column that changes in every row cannot wrap.
    const BATCH: usize = u8::MAX as usize;
    for start in (0..a.height).step_by(BATCH) {
        let mut counts = [0u8; CELLS];
        for y in start..(start + BATCH).min(a.height) {
            let (ra, rb) = (a.row(y), b.row(y));
            let changed = if band.contains(&y) {
                let mut row = 0u8;
                for ((count, &left), &right) in counts.iter_mut().zip(ra).zip(rb) {
                    let diff = u8::from(!same(left, right));
                    *count += diff;
                    row += diff;
                }
                usize::from(row)
            } else {
                differences(ra, rb)
            };
            changes.rows += usize::from(changed != 0);
            changes.cells += changed;
        }
        for (total, count) in changes.by_column.iter_mut().zip(counts) {
            *total += usize::from(count);
        }
    }
    changes
}

/// A row is blank (over `cols`) when all its cells are within tolerance.
fn plain(row: &[u8], cols: &[usize]) -> bool {
    let (mut lo, mut hi) = (u8::MAX, u8::MIN);
    for &c in cols {
        lo = lo.min(row[c]);
        hi = hi.max(row[c]);
        if hi - lo > CELL_TOLERANCE {
            return false;
        }
    }
    true
}

#[derive(Debug, Clone, Copy, Default)]
struct Score {
    bad: usize,
    total: usize,
    /// Rows with content that lined up.
    info: usize,
}

impl Score {
    fn ratio(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.bad as f64 / self.total as f64
        }
    }
}

struct Cmp<'a> {
    a: &'a Sig,
    b: &'a Sig,
    cols: &'a [usize],
    /// One for each selected column, zero for fixed cells.
    mask: &'a [u8; CELLS],
    plain_a: Vec<bool>,
    plain_b: Vec<bool>,
}

impl Cmp<'_> {
    // A fixed divider can leave several runs of moving content. Compare
    // full rows in byte lanes and discard the fixed cells before summing.
    // Keep one copy outside the different score iterators' dense loops.
    #[inline(never)]
    fn gapped_differences(&self, a: &[u8], b: &[u8]) -> usize {
        if let (Some(a), Some(b)) = (a.first_chunk::<CELLS>(), b.first_chunk::<CELLS>()) {
            let mut bad = 0u8;
            for i in 0..CELLS {
                bad += u8::from(!same(a[i], b[i])) & self.mask[i];
            }
            usize::from(bad)
        } else {
            self.cols.iter().filter(|&&c| !same(a[c], b[c])).count()
        }
    }

    /// Stop as soon as the number of differing active cells exceeds `allowed`.
    fn score(&self, pairs: impl Iterator<Item = (usize, usize)>, allowed: usize) -> Option<Score> {
        let count = self.cols.len();
        // Columns are nonempty, sorted and unique. Fixed sidebars can leave
        // one contiguous span that still benefits from a dense comparison.
        let first = self.cols[0];
        let end = self.cols[count - 1] + 1;
        let mut s = Score::default();
        for (ya, yb) in pairs {
            let (ra, rb) = (self.a.row(ya), self.b.row(yb));
            if self.plain_a[ya] && self.plain_b[yb] && same(ra[first], rb[first]) {
                continue; // blank in both: no evidence either way
            }
            let bad = if end - first == count {
                differences(&ra[first..end], &rb[first..end])
            } else {
                self.gapped_differences(ra, rb)
            };
            s.bad += bad;
            s.total += count;
            if bad * 8 <= count && !(self.plain_a[ya] && self.plain_b[yb]) {
                s.info += 1;
            }
            if s.bad > allowed {
                return None;
            }
        }
        Some(s)
    }
}

/// Even counting every blank row in the denominator, a candidate above this
/// budget cannot win. Round the tie bound up so rounding never loses a tie.
fn mismatch_budget(possible: usize, best: Option<f64>) -> usize {
    let possible = possible as f64;
    let allowed = (possible * MATCH_TOLERANCE) as usize;
    match best {
        Some(ratio) => allowed.min(((ratio + TIE_EPSILON) * possible).ceil() as usize),
        None => allowed,
    }
}

/// Fixed rows at the top and bottom of a pair.
fn fixed_bands(a: &Sig, b: &Sig) -> (usize, usize) {
    let h = a.height;
    let limit = h / 3;
    let header = (0..limit).take_while(|&y| rows_equal(a.row(y), b.row(y))).count();
    let footer = (0..limit).take_while(|&i| rows_equal(a.row(h - 1 - i), b.row(h - 1 - i))).count();
    (header, footer)
}

/// Rows that must overlap for a match, at least.
fn min_overlap(band: usize) -> usize {
    (band / 4).max(8).min(band)
}

/// A hint for one match: the raw hint summed since the last kept frame,
/// the session's calibration, and whether the previous frame was rejected.
#[derive(Debug, Clone, Copy)]
struct HintCtx {
    raw: ScrollHint,
    cal: Calibration,
    rejected_last: bool,
}

/// Match frame `b` against `a`. `fixed` is the header/footer already known
/// for the session (the band matched is never larger than it).
fn match_sigs(a: &Sig, b: &Sig, fixed: Option<(usize, usize)>, hint: Option<HintCtx>) -> (Option<Offset>, MatchInfo) {
    let h = a.height;
    let mut info = MatchInfo {
        dy: None,
        header: 0,
        footer: 0,
        cells: a.cells,
        fixed_cells: 0,
        still: 0.0,
        rows_changed: 0.0,
        mismatch: None,
        candidate: None,
        hint: None,
    };
    let still_offset = Offset { dy: 0, header: 0, footer: 0 };
    let changes = in_place_changes(a, b, fixed);
    info.still = changes.cells as f64 / (h * a.cells) as f64;
    info.rows_changed = changes.rows as f64 / h as f64;
    if info.still <= UNCHANGED_TOLERANCE {
        info.dy = Some(0);
        return (Some(still_offset), info);
    }
    let in_place = info.rows_changed <= IN_PLACE_TOLERANCE;
    let fallback = |mut info: MatchInfo| {
        if in_place {
            info.dy = Some(0);
            (Some(still_offset), info)
        } else {
            (None, info)
        }
    };

    let (mut header, mut footer) = fixed_bands(a, b);
    if let Some((fh, ff)) = fixed {
        header = header.max(fh);
        footer = footer.max(ff);
    }
    info.header = header;
    info.footer = footer;
    let (top, bottom) = (header, h.saturating_sub(footer));
    let band = bottom.saturating_sub(top);
    let need = min_overlap(band);
    if band == 0 || band <= need {
        return fallback(info);
    }

    let allowed_changes = band - (FIXED_COLUMN * band as f64).ceil() as usize;
    let mask = changes.by_column.map(|n| u8::from(n > allowed_changes));
    let cols: Vec<usize> = (0..a.cells).filter(|&c| mask[c] != 0).collect();
    info.fixed_cells = a.cells - cols.len();
    if cols.is_empty() {
        // The band didn't move at all; whatever changed is in the bands.
        return fallback(info);
    }
    let cmp = Cmp {
        a,
        b,
        plain_a: (0..h).map(|y| plain(a.row(y), &cols)).collect(),
        plain_b: (0..h).map(|y| plain(b.row(y), &cols)).collect(),
        cols: &cols,
        mask: &mask,
    };
    // A rejected hint may need this again during the full search.
    let still_band =
        std::cell::LazyCell::new(|| cmp.score((top..bottom).map(|y| (y, y)), usize::MAX).unwrap_or_default().ratio());

    // The best shift among `shifts`: (ratio, info rows, |dy|, dy).
    // The smallest positive mismatch ratio is at least 1 / (rows * columns).
    let only_zero_can_tie = |rows: usize| (rows * cols.len()) as f64 * TIE_EPSILON < 1.0;
    let search = |shifts: &mut dyn ShiftCandidates, limit: usize| {
        let mut best: Option<(f64, usize, usize, isize)> = None;
        while let Some(dy) = shifts.next_shift() {
            let d = dy.unsigned_abs();
            let n = band - d;
            // A zero-error winner with at least n informative rows also has
            // at least n rows of overlap, hence no larger |dy| than this shift.
            // Closer shifts may still win later in the center-first search.
            let require_exact = if let Some((0.0, info, _, _)) = best {
                if n <= info {
                    continue;
                }
                only_zero_can_tie(n)
            } else {
                limit == 0
            };
            // Scrolled down by d: b[top+i] shows what a[top+i+d] showed.
            let pair = move |i: usize| if dy > 0 { (top + i + d, top + i) } else { (top + i, top + i + d) };
            // Even two blank rows are skipped only if their first active
            // cells agree. A mismatch here rules out a zero-error overlap.
            let allowed = if require_exact {
                let (ya, yb) = pair(0);
                if !same(a.row(ya)[cols[0]], b.row(yb)[cols[0]]) {
                    continue;
                }
                0
            } else {
                let allowed = mismatch_budget(n * cols.len(), best.map(|b| b.0)).min(limit);
                if n > 64 {
                    // Every sampled mismatch also counts in the full overlap.
                    // Keep the sparse pass's own rejection threshold as well.
                    let sample = (0..n).step_by(7);
                    let sparse = ((sample.len() * cols.len()) as f64 * (2.0 * MATCH_TOLERANCE)) as usize;
                    if cmp.score(sample.map(pair), sparse.min(allowed)).is_none() {
                        continue;
                    }
                }
                allowed
            };
            let Some(s) = cmp.score((0..n).map(pair), allowed) else { continue };
            let r = s.ratio();
            if s.info < MIN_INFO_ROWS || r > MATCH_TOLERANCE {
                continue;
            }
            let better = match best {
                None => true,
                Some((br, bi, bd, _)) => {
                    r < br - TIE_EPSILON || ((r - br).abs() <= TIE_EPSILON && (s.info > bi || (s.info == bi && d < bd)))
                }
            };
            if better {
                best = Some((r, s.info, d, dy));
            }
            if matches!(best, Some((0.0, info, _, _)) if info >= shifts.max_remaining_overlap(band)) {
                break;
            }
        }
        best
    };
    // Whether the best shift holds up: clearly better than not moving,
    // lines up where the new rows join, and the new rows really moved.
    let holds = |ratio: f64, dy: isize| -> bool {
        let d = dy.unsigned_abs();
        // A perfect overlap already passes the non-negative still threshold,
        // and its edge is a subset with no bad cells. Fresh rows lie outside
        // that overlap and must always be checked for a torn frame.
        if ratio > 0.0 {
            if ratio > *still_band * 0.5 {
                return false;
            }
            let n = band - d;
            let k = (n / 8).max(16).min(n);
            let pair = move |i: usize| if dy > 0 { (top + i + d, top + i) } else { (top + i, top + i + d) };
            let edge = if dy > 0 { n - k..n } else { 0..k };
            let edge = cmp.score(edge.map(pair), usize::MAX);
            if !matches!(edge, Some(e) if e.ratio() <= MATCH_TOLERANCE) {
                return false;
            }
        }
        // The rows that would be added must have moved: rows that are where
        // they were in the last frame are a stale part of a torn frame.
        let (ext_top, ext_bottom) = match fixed {
            Some((fh, ff)) => (fh, h - ff),
            None => (top, bottom),
        };
        let fresh = if dy > 0 { ext_bottom.saturating_sub(d)..ext_bottom } else { ext_top..(ext_top + d).min(h) };
        let (mut content, mut stale) = (0usize, 0usize);
        for y in fresh {
            if cmp.plain_a[y] && cmp.plain_b[y] {
                continue;
            }
            content += 1;
            stale += usize::from(cols.iter().all(|&c| same(a.row(y)[c], b.row(y)[c])));
        }
        !(content >= 2 && stale * 2 > content)
    };
    let max_shift = band - need;
    let found = |info: &mut MatchInfo, dy: isize| {
        info.dy = Some(dy);
        Some(Offset { dy, header, footer })
    };

    // The hint's window first.
    let window = hint.as_ref().and_then(|h| {
        let expected = h.cal.expect(&h.raw);
        info.hint = Some((expected.round() as isize, HintUse::NoWindow));
        HintWindow::new(expected, h.raw.precise, max_shift)
    });
    if let Some(w) = window {
        let expected = hint.as_ref().map_or(0.0, |h| h.cal.expect(&h.raw));
        let mut shifts = w.shifts_near(expected);
        if let Some((ratio, _, _, dy)) = search(&mut shifts, usize::MAX) {
            if holds(ratio, dy) {
                info.candidate = Some(dy);
                info.mismatch = Some(ratio);
                if let Some((_, u)) = info.hint.as_mut() {
                    *u = HintUse::Window;
                }
                let off = found(&mut info, dy);
                return (off, info);
            }
        }
    }

    // Every shift.
    // Scan for a zero-error overlap first when even one bad cell would
    // lose to it. Such an overlap also passes every sparse subset. Keep
    // the same candidate order and tie breaks, and retry with the usual
    // tolerance if there is no perfect match.
    let full_search = |limit| search(&mut AllShifts::new(max_shift), limit);
    let perfect = if only_zero_can_tie(band) { full_search(0) } else { None };
    let near = || {
        // Distinct bad / (rows * columns) ratios differ by at least
        // 1 / (band² * columns). Avoid approximate tie chains on tall frames.
        const LIMIT: usize = 4;
        let cells = (band * cols.len()) as f64;
        if cells * band as f64 * TIE_EPSILON >= 0.5 {
            return None;
        }
        // A shift rejected by this extra cap has at least LIMIT + 1 bad
        // cells, even when rejected in the sparse pass. Its denominator
        // cannot exceed cells. Retry normally unless the winner is safe.
        full_search(LIMIT).filter(|&(r, ..)| r * cells <= LIMIT as f64)
    };
    let Some((ratio, _, _, dy)) = perfect.or_else(near).or_else(|| full_search(usize::MAX)) else {
        return fallback(info);
    };
    info.candidate = Some(dy);
    info.mismatch = Some(ratio);
    if !holds(ratio, dy) {
        return fallback(info);
    }
    if let Some(h) = &hint {
        if window.is_some() {
            if let Some((_, u)) = info.hint.as_mut() {
                *u = HintUse::Outside;
            }
        }
        if !plausible(&h.cal, &h.raw, dy, ratio, h.rejected_last) {
            if let Some((_, u)) = info.hint.as_mut() {
                *u = HintUse::Rejected;
            }
            return fallback(info);
        }
    }
    let off = found(&mut info, dy);
    (off, info)
}

/// The shift from frame `a` to frame `b` (same size). `dy == 0` when the
/// scrolling part didn't move; `None` when nothing lines up.
pub fn find_offset(a: &Frame, b: &Frame) -> Option<Offset> {
    if a.width != b.width || a.height != b.height || a.bpp != b.bpp || !a.has_valid_layout() || !b.has_valid_layout() {
        return None;
    }
    match_sigs(&Sig::of(a), &Sig::of(b), None, None).0
}

/// Counts for the end-of-session log line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub pushed: usize,
    pub unchanged: usize,
    pub restarted: usize,
    pub appended: usize,
    pub prepended: usize,
    pub moved: usize,
    pub lost: usize,
    pub mismatched: usize,
    /// Frames that came with a scroll hint; matched inside its window;
    /// rejected as going against it.
    pub hinted: usize,
    pub hint_window: usize,
    pub hint_rejected: usize,
    /// Fixed header and footer of the stitch (0 until the first scroll).
    pub header: usize,
    pub footer: usize,
    /// Rows stitched above and below the first frame's view.
    pub rows_up: usize,
    pub rows_down: usize,
    pub width: usize,
    pub height: usize,
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} frames pushed: {} appended, {} prepended, {} moved, {} unchanged, {} restarted, {} lost, {} mismatched; \
             {} hinted ({} in window, {} rejected); \
             header {} px, footer {} px, +{} px above, +{} px below; image {}×{}",
            self.pushed,
            self.appended,
            self.prepended,
            self.moved,
            self.unchanged,
            self.restarted,
            self.lost,
            self.mismatched,
            self.hinted,
            self.hint_window,
            self.hint_rejected,
            self.header,
            self.footer,
            self.rows_up,
            self.rows_down,
            self.width,
            self.height
        )
    }
}

/// Builds the tall image frame by frame.
#[derive(Debug, Clone)]
pub struct ScrollStitcher {
    max_height: usize,
    max_bytes: usize,
    too_large: bool,
    width: usize,
    bpp: usize,
    /// Fixed bands, known once the content first scrolled (`None` before).
    bands: Option<(usize, usize)>,
    /// Rows above the first frame's view, nearest first (reversed).
    up: Vec<u8>,
    /// Header, first view, appended rows and footer, in display order.
    /// This is already the final bitmap when nothing was prepended.
    down: Vec<u8>,
    up_growth: StripGrowth,
    down_growth: StripGrowth,
    /// Start of the last kept band, relative to the first view's band.
    view: isize,
    /// Matching needs only the signature, never a second copy of the pixels.
    last: Option<Sig>,
    frames: usize,
    /// Frames in a row that lined up with nothing.
    lost: usize,
    match_info: Option<MatchInfo>,
    summary: Summary,
    /// Hints summed since the last kept frame.
    hint: Option<ScrollHint>,
    calibration: Calibration,
    /// The last frame was rejected against its hint.
    rejected_last: bool,
}

/// Byte limits for one geometric growth step. Keep the original boundaries
/// even when subsequent frames add strips of a different size.
#[derive(Debug, Clone, Default)]
struct StripGrowth {
    /// End of the full growth step.
    target: usize,
    /// End of the current half, possibly deferred until the next request.
    pending: usize,
    /// End of the current reservation within that half.
    reservation_end: usize,
    /// Requests left in this reservation. One means take the rest.
    remaining: usize,
}

impl StripGrowth {
    fn capacity(&mut self, required: usize, extra: usize, limit: usize, both_ends: bool) -> usize {
        debug_assert!(extra > 0 && required <= limit);
        const MAX_GROWTHS: usize = 8;
        if required > self.reservation_end {
            self.reservation_end = self.next_reservation(required, extra, limit, both_ends);
            self.remaining = MAX_GROWTHS - 1;
            return required;
        }

        // A reversal may have used some of the budget at the other end.
        // A cloned Vec can also need growth inside a completed reservation.
        let end = self.reservation_end.min(limit);
        if self.remaining <= 1 {
            return end;
        }
        // Keep the first speculative growth small when a large jump gives
        // way to fine steps. Give it one share of the full growth budget,
        // then spread the rest evenly over the requests still available.
        let strips = 1 + (end - required) / extra;
        let shares = if self.remaining == MAX_GROWTHS - 1 { MAX_GROWTHS } else { self.remaining };
        let now = strips / shares;
        self.remaining -= 1;
        required + now.saturating_sub(1) * extra
    }

    fn next_reservation(&mut self, required: usize, extra: usize, limit: usize, both_ends: bool) -> usize {
        // The other end may have grown since either boundary was set.
        if required <= self.pending {
            return self.pending.min(limit);
        }
        let spare = if both_ends { required / 8 } else { required / 4 };
        let steps = spare / extra;
        let boundary = if required > self.target {
            self.target = (required + steps * extra).min(limit);
            required + steps / 2 * extra
        } else {
            self.target
        };
        self.pending = boundary.min(limit);
        // With room for four strips, split each half once. This keeps
        // fewer unused rows live alongside the next input frame.
        if steps < 4 {
            return self.pending;
        }
        let remaining = (self.pending - required) / extra;
        required + remaining / 2 * extra
    }
}

fn reverse_rows(data: &mut [u8], row_bytes: usize) {
    // Pair the two ends without touching an unpaired middle row.
    let middle = data.len() / row_bytes / 2 * row_bytes;
    let (front, back) = data.split_at_mut(middle);
    for (a, b) in front.chunks_exact_mut(row_bytes).zip(back.rchunks_exact_mut(row_bytes)) {
        a.swap_with_slice(b);
    }
}

// Share the row-copy loop across strip growth, preview and export.
#[inline(never)]
fn append_reversed_rows(dest: &mut Vec<u8>, rows: &[u8], row_bytes: usize) {
    for row in rows.rchunks_exact(row_bytes) {
        dest.extend_from_slice(row);
    }
}

/// Consume the source from the tail. Releasing each chunk before reserving
/// the next keeps the extra live storage to one chunk for tight buffers.
fn append_reversed_chunks(dest: &mut Vec<u8>, mut src: Vec<u8>, chunk: usize, row_bytes: usize) {
    loop {
        let keep = src.len().saturating_sub(chunk);
        let rows = &src[keep..];
        dest.reserve_exact(rows.len());
        append_reversed_rows(dest, rows, row_bytes);
        if keep == 0 {
            break;
        }
        src.truncate(keep);
        src.shrink_to_fit();
    }
}

/// For long reversals shift the lower bitmap just once.
fn merge_up_rows(down: &mut Vec<u8>, mut header: usize, mut up: Vec<u8>, chunk: usize, row_bytes: usize) {
    let len = up.len();
    if len > 2 * chunk {
        append_reversed_chunks(down, up, chunk, row_bytes);
        down[header..].rotate_right(len);
        return;
    }
    if len > chunk {
        insert_up_rows(down, header, &up[len - chunk..], row_bytes);
        up.truncate(len - chunk);
        up.shrink_to_fit();
        header += chunk;
    }
    insert_up_rows(down, header, &up, row_bytes);
}

/// Grow the reversed upper bitmap. The header belongs above the new rows.
fn merge_down_rows(up: &mut Vec<u8>, header: usize, mut down: Vec<u8>, chunk: usize, row_bytes: usize) {
    if down.len() > 2 * chunk {
        // Draining the front for each chunk repeatedly moves the entire
        // remainder. Instead restore the lower rows once after the transfer.
        let split = up.len();
        append_reversed_chunks(up, down, chunk, row_bytes);
        reverse_rows(&mut up[split..], row_bytes);
        // [reversed upper, header, body] -> [header, upper, body].
        reverse_rows(&mut up[split..split + header], row_bytes);
        reverse_rows(&mut up[..split + header], row_bytes);
        return;
    }
    up.reserve_exact(chunk);
    append_reversed_rows(up, &down[..header], row_bytes);
    reverse_rows(up, row_bytes);
    up.extend_from_slice(&down[header..chunk]);
    if chunk < down.len() {
        down.drain(..chunk);
        down.shrink_to_fit();
        up.reserve_exact(down.len());
        up.extend_from_slice(&down);
    }
}

/// Insert a strip stored nearest-row first into a display-order bitmap.
fn insert_up_rows(down: &mut Vec<u8>, at: usize, rows: &[u8], row_bytes: usize) {
    let n = rows.len();
    let end = down.len();
    down.reserve_exact(n);
    if n <= end - at {
        // Copy the tail straight to its final position instead of zeroing
        // new space that would immediately be overwritten.
        down.extend_from_within(end - n..);
        down.copy_within(at..end - n, at + n);
    } else {
        down.resize(end + n, 0);
        down.copy_within(at..end, at + n);
    }
    for (dest, src) in down[at..at + n].chunks_exact_mut(row_bytes).zip(rows.rchunks_exact(row_bytes)) {
        dest.copy_from_slice(src);
    }
}

impl ScrollStitcher {
    /// Stop growing at `max_height` rows ([`MAX_HEIGHT`] is a good default).
    pub fn new(max_height: usize) -> Self {
        ScrollStitcher {
            max_height: max_height.max(1),
            max_bytes: MAX_OUTPUT_BYTES,
            too_large: false,
            width: 0,
            bpp: 0,
            bands: None,
            up: Vec::new(),
            down: Vec::new(),
            up_growth: StripGrowth::default(),
            down_growth: StripGrowth::default(),
            view: 0,
            last: None,
            frames: 0,
            lost: 0,
            match_info: None,
            summary: Summary::default(),
            hint: None,
            calibration: Calibration::default(),
            rejected_last: false,
        }
    }

    /// Frames kept (the first one plus every one that added rows).
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// The content has scrolled: at least one frame added rows.
    pub fn scrolled(&self) -> bool {
        self.frames > 1
    }

    pub fn width(&self) -> usize {
        self.width
    }

    fn row_bytes(&self) -> usize {
        self.width * self.bpp
    }

    fn rows_of(&self, v: &[u8]) -> usize {
        v.len().checked_div(self.row_bytes()).unwrap_or(0)
    }

    fn total_rows(&self) -> usize {
        self.rows_of(&self.up) + self.rows_of(&self.down)
    }

    pub fn height(&self) -> usize {
        self.total_rows().min(self.max_height)
    }

    pub fn bytes_per_pixel(&self) -> usize {
        self.bpp
    }

    /// How the last pushed frame was matched (for logs).
    pub fn last_match(&self) -> Option<&MatchInfo> {
        self.match_info.as_ref()
    }

    /// What the hints have taught so far.
    pub fn calibration(&self) -> Calibration {
        self.calibration
    }

    /// Counts so far (for the end-of-session log line).
    pub fn summary(&self) -> Summary {
        let mut s = self.summary;
        let (h, f) = self.bands.unwrap_or((0, 0));
        s.header = h;
        s.footer = f;
        s.rows_up = self.rows_of(&self.up);
        s.rows_down = self.rows_of(&self.down).saturating_sub(self.last.as_ref().map_or(0, |sig| sig.height));
        s.width = self.width;
        s.height = self.height();
        s
    }

    /// The stitched pixels: header, rows above, first view and rows below,
    /// footer; `height()` rows of `width() × bpp` bytes.
    pub fn image(&self) -> Vec<u8> {
        let rb = self.row_bytes();
        let mut out = Vec::with_capacity(self.height() * rb);
        let (header, rest) = self.down.split_at(self.bands.map_or(0, |(hd, _)| hd * rb));
        out.extend_from_slice(header);
        append_reversed_rows(&mut out, &self.up, rb.max(1));
        out.extend_from_slice(rest);
        out
    }

    /// Consume the stitcher, returning `(width, height, pixels)`.
    pub fn into_image(self) -> (usize, usize, Vec<u8>) {
        let width = self.width;
        let bpp = self.bpp;
        let height = self.height();
        let px = if self.up.is_empty() {
            self.down
        } else {
            let row_bytes = width * bpp;
            let ScrollStitcher { mut up, mut down, bands, last, match_info, .. } = self;
            let header_bytes = bands.map_or(0, |(header, _)| header * row_bytes);
            let up_len = up.len();
            let required = up_len + down.len();
            // The last input coexisted with the stitch and added at most
            // |dy| rows. Its overlap therefore already fit above the final
            // pixel count. Release the signature before growing either side.
            let shift = match_info.and_then(|info| info.dy).unwrap_or(0).unsigned_abs();
            let overlap = last.map_or(0, |sig| sig.height.saturating_sub(shift)) * row_bytes;
            let needs_growth = required > up.capacity().max(down.capacity());
            let chunk_size = |len: usize| {
                if !needs_growth {
                    return len;
                }
                // Reuse the overlap when possible. For two tight buffers
                // the smaller side is at most half the output, so a twelfth
                // of it adds at most 1/24 of the output, rounded up to a row.
                const MAX_CHUNKS: usize = 12;
                ((len / row_bytes).div_ceil(MAX_CHUNKS) * row_bytes).max(overlap).min(len)
            };
            if up.capacity() >= required || (down.capacity() < required && up.capacity() > down.capacity()) {
                let chunk = chunk_size(down.len()).max(header_bytes);
                merge_down_rows(&mut up, header_bytes, down, chunk, row_bytes);
                up
            } else {
                merge_up_rows(&mut down, header_bytes, up, chunk_size(up_len), row_bytes);
                down
            }
        };
        (width, height, px)
    }

    /// Consume the stitcher only when the final packed bitmap fits the
    /// platform export budget. This check runs before the large output
    /// vector is assembled.
    pub fn into_image_checked(self) -> Option<(usize, usize, Vec<u8>)> {
        let height = self.height();
        if self.too_large || !output_size_fits(self.width, height, self.bpp) {
            return None;
        }
        Some(self.into_image())
    }

    /// Check before keeping the first frame or growing either end. Remember
    /// the failure in case Done races the main queue's frame notification.
    fn fits_rows(&mut self, rows: usize) -> bool {
        self.too_large = !fits_budget(self.width, rows, self.bpp, self.max_bytes);
        !self.too_large
    }

    /// Start (or restart) the stitch from `frame`.
    fn start(&mut self, mut frame: Frame, sig: Option<Sig>) -> Push {
        self.width = frame.width;
        self.bpp = frame.bpp;
        let rows = frame.height.min(self.max_height);
        if !self.fits_rows(rows) {
            return Push::TooLarge;
        }
        self.bands = None;
        self.up.clear();
        let capped = frame.height >= self.max_height;
        self.last = Some(sig.unwrap_or_else(|| Sig::of(&frame)));
        frame.data.truncate(rows * self.row_bytes());
        self.down = frame.data;
        self.view = 0;
        self.frames = 1;
        self.lost = 0;
        self.hint = None;
        self.rejected_last = false;
        if capped {
            Push::Capped(self.height())
        } else {
            Push::Started
        }
    }

    /// Push a frame taken without a scroll hint.
    pub fn push(&mut self, frame: Frame) -> Push {
        self.push_hinted(frame, None)
    }

    /// Push a frame with what the scroll events since the previous frame
    /// said (see the module docs); `None` matches as [`Self::push`].
    pub fn push_hinted(&mut self, frame: Frame, hint: Option<ScrollHint>) -> Push {
        if self.too_large {
            return Push::TooLarge;
        }
        self.summary.pushed += 1;
        if let Some(h) = hint {
            self.summary.hinted += 1;
            self.hint = Some(match self.hint {
                // Line-based deltas only count by sign; mixing makes the
                // sum line-based.
                Some(acc) if acc.precise == h.precise => ScrollHint { dy: acc.dy + h.dy, precise: h.precise },
                Some(acc) => ScrollHint { dy: acc.dy.signum() + h.dy.signum(), precise: false },
                None => h,
            });
        }
        if !frame.has_valid_layout()
            || self
                .last
                .as_ref()
                .is_some_and(|last| frame.width != self.width || frame.height != last.height || frame.bpp != self.bpp)
        {
            self.summary.mismatched += 1;
            return Push::Mismatch;
        }
        let Some(last_sig) = &self.last else {
            self.match_info = None;
            return self.start(frame, None);
        };
        if self.total_rows() >= self.max_height {
            return Push::Capped(0);
        }
        let sig = Sig::of(&frame);
        let ctx = self.hint.filter(|h| h.dy != 0.0).map(|raw| HintCtx {
            raw,
            cal: self.calibration,
            rejected_last: self.rejected_last,
        });
        let (off, info) = match_sigs(last_sig, &sig, self.bands, ctx);
        self.match_info = Some(info);
        self.rejected_last = false;
        match info.hint.map(|h| h.1) {
            Some(HintUse::Window) => self.summary.hint_window += 1,
            Some(HintUse::Rejected) => {
                self.summary.hint_rejected += 1;
                self.rejected_last = true;
            }
            _ => {}
        }
        if let (Some(raw), Some(o)) = (ctx.map(|c| c.raw), off) {
            if o.dy != 0 {
                self.calibration.learn(&raw, o.dy);
            }
        }
        let Some(off) = off else {
            if !self.scrolled() {
                // Nothing stitched beyond the first frame: the newest
                // state is the better start (the user sees it now).
                self.summary.restarted += 1;
                self.start(frame, Some(sig));
                return Push::Restarted;
            }
            self.lost += 1;
            self.summary.lost += 1;
            return if self.lost >= LOST_LIMIT { Push::NoOverlap } else { Push::Lost(self.lost) };
        };
        self.lost = 0;
        if off.dy == 0 {
            // Identical, or changed in place (a caret, a hover): keep
            // comparing with the last kept frame, so small scroll steps add
            // up and a change that goes away again costs nothing.
            self.summary.unchanged += 1;
            return Push::Unchanged;
        }
        self.apply(frame, sig, off)
    }

    /// Replace the footer with the new rows and the lowest view's footer.
    fn append_strip(&mut self, mut frame: Frame, new: usize, take: usize, footer: usize, limit: usize) {
        let rb = frame.row_bytes();
        let from = frame.height - footer - new;
        let required = self.down.len() + take * rb;
        self.down.truncate(self.down.len() - footer * rb);
        if required <= self.down.capacity() {
            self.down.extend_from_slice(frame.rows(from, from + take));
            self.down.extend_from_slice(frame.rows(frame.height - footer, frame.height));
            return;
        }

        let capacity = self.down_growth.capacity(required, take * rb, limit - self.up.len(), !self.up.is_empty());
        let packed = take + footer;
        let overlap = frame.height - packed;
        debug_assert!(overlap > 0); // A successful match keeps at least min_overlap rows.
        if required - self.down.capacity() > overlap * rb {
            // Growing all at once would use more than the released overlap.
            // Close any gap left by the height cap, then move the last
            // `overlap` rows over the discarded prefix. Keep that tail in
            // place and release each preceding chunk before growing again.
            if take < new {
                frame.data.copy_within(from * rb..(from + take) * rb, overlap * rb);
            }
            frame.data.copy_within(packed * rb.., 0);
            frame.retain_strip(0, packed, 0);
            while frame.height > overlap {
                let chunk = overlap.min(frame.height - overlap);
                self.down.reserve_exact(chunk * rb);
                self.down.extend_from_slice(frame.rows(overlap, overlap + chunk));
                frame.data.copy_within((overlap + chunk) * rb.., overlap * rb);
                frame.retain_strip(0, frame.height - chunk, 0);
            }
        } else {
            frame.retain_strip(from, take, footer);
        }
        self.down.reserve_exact(capacity - self.down.len());
        self.down.extend_from_slice(&frame.data);
    }

    /// Keep the highest header and store new rows nearest first.
    fn prepend_strip(&mut self, mut frame: Frame, new: usize, take: usize, header: usize, limit: usize) {
        let rb = frame.row_bytes();
        self.down[..header * rb].copy_from_slice(frame.rows(0, header));
        let mut end = header + new;
        let start = end - take;
        let required = self.up.len() + take * rb;
        if required > self.up.capacity() {
            let overlap = frame.height - end;
            debug_assert!(overlap > 0);
            let split = required - self.up.capacity() > overlap * rb;
            if split && self.up.is_empty() {
                // Reverse through the nearest row first. The header and any
                // rows beyond the cap land at the tail, so reusing this buffer
                // requires no shift of the kept pixels.
                reverse_rows(&mut frame.data[..end * rb], rb);
                frame.retain_strip(0, take, 0);
                self.up = frame.data;
                return;
            }
            let both_ends = self.down.len() > frame.height * rb;
            let capacity = self.up_growth.capacity(required, take * rb, limit - self.down.len(), both_ends);
            frame.retain_strip(0, end, 0);
            while split && end - start > overlap {
                // Release the nearest rows before reserving the rest. The
                // higher rows stay in place, even with a partial last strip.
                self.up.reserve_exact(overlap * rb);
                append_reversed_rows(&mut self.up, frame.rows(end - overlap, end), rb);
                end -= overlap;
                frame.retain_strip(0, end, 0);
            }
            self.up.reserve_exact(capacity - self.up.len());
        }
        append_reversed_rows(&mut self.up, frame.rows(start, end), rb);
    }

    /// Fit `frame`, shifted by `off.dy` from the last kept frame, into the
    /// stitch.
    fn apply(&mut self, frame: Frame, sig: Sig, off: Offset) -> Push {
        let h = frame.height;
        let rb = frame.row_bytes();
        let (hd, ft) = *self.bands.get_or_insert((off.header, off.footer));
        let band = h - hd - ft;
        let new_view = self.view + off.dy;
        let down_rows = (self.rows_of(&self.down) - hd - ft) as isize;
        let up_rows = self.rows_of(&self.up) as isize;
        let rows = self.total_rows();
        let room = self.max_height.saturating_sub(rows);
        let limit = self.max_bytes.min(self.max_height.saturating_mul(rb));
        let result = if new_view + band as isize > down_rows {
            // New rows below. The footer comes from the lowest view.
            let new = (new_view + band as isize - down_rows) as usize;
            let take = new.min(room);
            if !self.fits_rows(rows + take) {
                return Push::TooLarge;
            }
            self.append_strip(frame, new, take, ft, limit);
            self.summary.appended += 1;
            self.frames += 1;
            if take < new || take == room {
                Push::Capped(take)
            } else {
                Push::Appended(take)
            }
        } else if new_view < -up_rows {
            // New rows above. The header comes from the highest view.
            let new = (-up_rows - new_view) as usize;
            let take = new.min(room);
            if !self.fits_rows(rows + take) {
                return Push::TooLarge;
            }
            self.prepend_strip(frame, new, take, hd, limit);
            self.summary.prepended += 1;
            self.frames += 1;
            if take < new || take == room {
                Push::Capped(take)
            } else {
                Push::Prepended(take)
            }
        } else {
            self.summary.moved += 1;
            Push::Moved
        };
        self.view = new_view;
        self.last = Some(sig);
        self.hint = None;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A "page": every row has a distinct grayscale pattern.
    fn page(height: usize, width: usize) -> Vec<Vec<u8>> {
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| {
                        // Blank every 5th row, like line spacing.
                        if y % 5 == 4 {
                            255
                        } else {
                            ((y * 31 + x * 7 + (y * x) % 13) % 251) as u8
                        }
                    })
                    .collect()
            })
            .collect()
    }

    /// A sticky header row `y`: a bar with a few "icons" (not blank).
    fn header_row(y: usize, w: usize) -> Vec<u8> {
        (0..w).map(|x| if x % 9 < 2 { 230 } else { 20 + y as u8 }).collect()
    }

    /// A sticky footer row, `i` rows from the bottom (an input bar).
    fn footer_row(i: usize, w: usize) -> Vec<u8> {
        (0..w).map(|x| (x % 3) as u8 * 40 + i as u8).collect()
    }

    /// The viewport of `page` scrolled to `scroll`, with sticky `header` and
    /// `footer` rows of their own.
    fn view(page: &[Vec<u8>], scroll: usize, h: usize, header: usize, footer: usize) -> Frame {
        let w = page[0].len();
        let mut data = Vec::new();
        for y in 0..h {
            if y < header {
                data.extend(header_row(y, w));
            } else if y >= h - footer {
                data.extend(footer_row(h - y, w));
            } else {
                data.extend_from_slice(&page[scroll + y - header]);
            }
        }
        Frame::new(w, h, 1, data).unwrap()
    }

    /// Header once, page rows `from..to + band`, footer once.
    fn expected(page: &[Vec<u8>], from: usize, to: usize, h: usize, header: usize, footer: usize) -> Vec<u8> {
        let w = page[0].len();
        let mut out = Vec::new();
        for y in 0..header {
            out.extend(header_row(y, w));
        }
        for row in &page[from..to + h - header - footer] {
            out.extend_from_slice(row);
        }
        for y in h - footer..h {
            out.extend(footer_row(h - y, w));
        }
        out
    }

    /// Deterministic ±`amp` noise on every byte (anti-aliasing, compression).
    fn noisy(mut f: Frame, seed: u32, amp: u8) -> Frame {
        let mut s = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
        for v in &mut f.data {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let n = (s % (2 * u32::from(amp) + 1)) as i32 - i32::from(amp);
            *v = (i32::from(*v) + n).clamp(0, 255) as u8;
        }
        f
    }

    #[test]
    fn plain_scroll_stitches_exactly() {
        let p = page(400, 32);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        assert_eq!(s.push(view(&p, 0, 100, 0, 0)), Push::Started);
        assert_eq!(s.push(view(&p, 37, 100, 0, 0)), Push::Appended(37));
        assert_eq!(s.push(view(&p, 37, 100, 0, 0)), Push::Unchanged);
        assert_eq!(s.push(view(&p, 90, 100, 0, 0)), Push::Appended(53));
        assert_eq!(s.push(view(&p, 160, 100, 0, 0)), Push::Appended(70));
        assert_eq!(s.frames(), 4);
        assert_eq!(s.height(), 260);
        assert_eq!(s.image(), expected(&p, 0, 160, 100, 0, 0));
    }

    #[test]
    fn sticky_header_and_footer_appear_once() {
        let p = page(400, 24);
        let (h, hd, ft) = (120, 14, 9);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 0, h, hd, ft));
        let off = find_offset(&view(&p, 0, h, hd, ft), &view(&p, 25, h, hd, ft)).unwrap();
        assert_eq!(off, Offset { dy: 25, header: hd, footer: ft });
        assert_eq!(s.push(view(&p, 25, h, hd, ft)), Push::Appended(25));
        assert_eq!(s.push(view(&p, 60, h, hd, ft)), Push::Appended(35));
        assert_eq!(s.height(), h + 60);
        assert_eq!(s.image(), expected(&p, 0, 60, h, hd, ft));
        let sum = s.summary();
        assert_eq!((sum.header, sum.footer, sum.rows_down, sum.appended), (hd, ft, 60, 2));
    }

    #[test]
    fn sticky_bands_with_many_offsets_including_tiny_ones() {
        // A chat page: fixed top nav (30 rows), fixed input bar at the
        // bottom (40 rows), a scrolling list between. Momentum scrolling
        // delivers steps of a few pixels, then bigger ones, then a coast.
        let p = page(1200, 48);
        let (h, hd, ft) = (200, 30, 40);
        let steps = [1usize, 2, 3, 1, 5, 8, 13, 40, 90, 97, 60, 21, 7, 3, 2, 1, 1];
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 0, h, hd, ft));
        let mut at = 0;
        for d in steps {
            at += d;
            assert_eq!(s.push(view(&p, at, h, hd, ft)), Push::Appended(d), "step {d} to {at}");
        }
        assert_eq!(s.image(), expected(&p, 0, at, h, hd, ft));
        assert_eq!(s.frames(), steps.len() + 1);
    }

    #[test]
    fn noise_from_antialiasing_or_compression_is_tolerated() {
        let p = page(800, 48);
        let (h, hd, ft) = (160, 20, 24);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(noisy(view(&p, 0, h, hd, ft), 1, 2));
        let mut at = 0;
        for (i, d) in [3usize, 17, 44, 2, 61].into_iter().enumerate() {
            at += d;
            let r = s.push(noisy(view(&p, at, h, hd, ft), i as u32 + 2, 2));
            assert_eq!(r, Push::Appended(d), "step {i}: {:?}", s.last_match());
        }
        // Noise only, no scroll: unchanged.
        assert_eq!(s.push(noisy(view(&p, at, h, hd, ft), 99, 2)), Push::Unchanged);
        assert_eq!(s.height(), h + at);
    }

    #[test]
    fn chat_opened_at_its_newest_message_is_captured_by_scrolling_up() {
        // The user's case: a chat web app opens scrolled to the bottom;
        // the history is above. v0.6.2 dropped every upward frame
        // (ScrolledUp), so the count stayed at 1.
        let p = page(900, 40);
        let (h, hd, ft) = (180, 24, 36);
        let bottom = 900 - (h - hd - ft);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, bottom, h, hd, ft));
        let mut at = bottom;
        for d in [4usize, 30, 75, 2, 88, 51] {
            at -= d;
            assert_eq!(s.push(view(&p, at, h, hd, ft)), Push::Prepended(d), "to {at}");
        }
        assert_eq!(s.frames(), 7);
        assert_eq!(s.image(), expected(&p, at, bottom, h, hd, ft));
    }

    #[test]
    fn scrolling_back_over_stitched_rows_adds_nothing() {
        let p = page(600, 32);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 100, 100, 10, 10));
        assert_eq!(s.push(view(&p, 140, 100, 10, 10)), Push::Appended(40));
        assert_eq!(s.push(view(&p, 120, 100, 10, 10)), Push::Moved);
        assert_eq!(s.push(view(&p, 105, 100, 10, 10)), Push::Moved);
        assert_eq!(s.push(view(&p, 80, 100, 10, 10)), Push::Prepended(20));
        assert_eq!(s.push(view(&p, 140, 100, 10, 10)), Push::Moved);
        assert_eq!(s.push(view(&p, 200, 100, 10, 10)), Push::Appended(60));
        assert_eq!(s.image(), expected(&p, 80, 200, 100, 10, 10));
    }

    #[test]
    fn retina_frames_with_odd_pixel_offsets() {
        // 2× frames: every logical row is two device rows, and scroll steps
        // land on any device row.
        let logical = page(500, 30);
        let p: Vec<Vec<u8>> = logical
            .iter()
            .flat_map(|r| {
                let wide: Vec<u8> = r.iter().flat_map(|&v| [v, v]).collect();
                [wide.clone(), wide]
            })
            .collect();
        let (h, hd, ft) = (240, 28, 44);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 0, h, hd, ft));
        let mut at = 0;
        for d in [1usize, 3, 7, 2, 33, 101, 5] {
            at += d;
            assert_eq!(s.push(view(&p, at, h, hd, ft)), Push::Appended(d), "to {at}: {:?}", s.last_match());
        }
        assert_eq!(s.image(), expected(&p, 0, at, h, hd, ft));
    }

    #[test]
    fn a_fixed_sidebar_does_not_block_the_match() {
        // A chat web app captured with its sidebar: the left quarter (a
        // conversation list) never moves while the messages scroll.
        let p = page(700, 48);
        let w = 64;
        let side = |y: usize| -> Vec<u8> { (0..16).map(|x| ((y * 13 + x * 5) % 200) as u8 + 30).collect() };
        let frame = |at: usize| {
            let f = view(&p, at, 150, 20, 30);
            let mut data = Vec::new();
            for y in 0..150 {
                data.extend(side(y));
                data.extend_from_slice(&f.data[y * 48..(y + 1) * 48]);
            }
            Frame::new(w, 150, 1, data).unwrap()
        };
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(frame(0));
        let mut at = 0;
        for d in [2usize, 25, 60, 4] {
            at += d;
            assert_eq!(s.push(frame(at)), Push::Appended(d), "to {at}: {:?}", s.last_match());
        }
        assert!(s.last_match().unwrap().fixed_cells >= 16);
        // The message column is exact.
        let img = s.image();
        let exp = expected(&p, 0, at, 150, 20, 30);
        for y in 0..s.height() {
            assert_eq!(&img[y * w + 16..(y + 1) * w], &exp[y * 48..(y + 1) * 48], "row {y}");
        }
    }

    #[test]
    fn overlay_scrollbar_appearing_and_moving_is_tolerated() {
        // macOS overlay scrollbars fade in when scrolling starts and the
        // thumb moves with the content: the rightmost columns differ on
        // many rows of every pair.
        let p = page(900, 64);
        let frame = |at: usize, bar: bool| {
            let mut f = view(&p, at, 200, 20, 20);
            if bar {
                let thumb = 20 + at * 160 / 900;
                for y in 20..180 {
                    let v = if (thumb..thumb + 40).contains(&y) { 90 } else { 200 };
                    f.data[y * 64 + 62..y * 64 + 64].fill(v);
                }
            }
            f
        };
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(frame(0, false));
        let mut at = 0;
        for d in [6usize, 30, 3, 80] {
            at += d;
            assert_eq!(s.push(frame(at, true)), Push::Appended(d), "to {at}: {:?}", s.last_match());
        }
        assert_eq!(s.height(), 200 + at);
    }

    #[test]
    fn hud_free_frames_stitch_exactly() {
        // With Lumora excluded from the capture, frames carry only the
        // page; nothing of ours ends up in the image.
        let p = page(500, 40);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 0, 120, 16, 24));
        for at in [10usize, 45, 90] {
            assert!(matches!(s.push(view(&p, at, 120, 16, 24)), Push::Appended(_)));
        }
        assert_eq!(s.image(), expected(&p, 0, 90, 120, 16, 24));
    }

    #[test]
    fn a_torn_frame_is_skipped() {
        let p = page(800, 32);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 0, 160, 0, 0));
        assert_eq!(s.push(view(&p, 40, 160, 0, 0)), Push::Appended(40));
        // Top half already at 80, bottom half still at 40 (mid-redraw).
        let mut torn = view(&p, 80, 160, 0, 0);
        let old = view(&p, 40, 160, 0, 0);
        torn.data[80 * 32..].copy_from_slice(&old.data[80 * 32..]);
        assert!(matches!(s.push(torn), Push::Lost(1) | Push::Unchanged), "{:?}", s.last_match());
        assert_eq!(s.push(view(&p, 80, 160, 0, 0)), Push::Appended(40));
        assert_eq!(s.image(), expected(&p, 0, 80, 160, 0, 0));
    }

    #[test]
    fn unchanged_and_caret_blink_are_dropped() {
        let p = page(200, 16);
        let a = view(&p, 10, 100, 0, 0);
        let mut b = a.clone();
        b.data[50 * 16 + 3] ^= 0xff; // one row differs: a caret
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(a.clone());
        assert_eq!(s.push(a), Push::Unchanged);
        assert_eq!(s.push(b), Push::Unchanged);
        assert_eq!(s.frames(), 1);
        assert_eq!(s.height(), 100);
    }

    #[test]
    fn scrolling_up_from_the_start_prepends() {
        let p = page(300, 16);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 50, 100, 0, 0));
        assert_eq!(find_offset(&view(&p, 50, 100, 0, 0), &view(&p, 20, 100, 0, 0)).map(|o| o.dy), Some(-30));
        assert_eq!(s.push(view(&p, 20, 100, 0, 0)), Push::Prepended(30));
        assert_eq!(s.push(view(&p, 80, 100, 0, 0)), Push::Appended(30));
        assert_eq!(s.image(), expected(&p, 20, 80, 100, 0, 0));
    }

    #[test]
    fn upward_export_reuses_the_upward_buffer_when_it_has_room() {
        let p = page(900, 16);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 800, 100, 10, 10));
        for at in [750, 700, 650, 600, 550, 500, 450] {
            assert_eq!(s.push(view(&p, at, 100, 10, 10)), Push::Prepended(50));
        }
        // Do not rely on a particular allocator's growth policy.
        s.up.reserve_exact(s.down.len());
        let pointer = s.up.as_ptr();
        let (_, height, pixels) = s.into_image();
        assert_eq!(height, 450);
        assert_eq!(pixels, expected(&p, 450, 800, 100, 10, 10));
        assert_eq!(pixels.as_ptr(), pointer);
    }

    #[test]
    fn mixed_export_reuses_downward_space_with_fixed_bands() {
        let p = page(500, 31);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        for pos in [120, 141, 119, 92] {
            s.push(view(&p, pos, 101, 7, 6));
        }
        assert_eq!((s.summary().rows_up, s.summary().rows_down), (28, 21));
        s.down.reserve_exact(s.up.len());
        let pointer = s.down.as_ptr();
        let want = expected(&p, 92, 141, 101, 7, 6);
        assert_eq!(s.image(), want);
        let (w, h, pixels) = s.into_image_checked().unwrap();
        assert_eq!(pixels.as_ptr(), pointer);
        assert_eq!((w, h, pixels), (31, 150, want));
    }

    #[test]
    fn split_export_preserves_odd_strips_and_sticky_bands_in_both_directions() {
        let p = page(480, 31);
        // 123 rows above the first view. Stop there to grow up, or
        // continue past the start to grow down (101 + 82 rows).
        for last in [123, 205] {
            let mut s = ScrollStitcher::new(MAX_HEIGHT);
            assert_eq!(s.push(view(&p, 123, 101, 7, 6)), Push::Started);
            for pos in [82, 41, 0] {
                assert_eq!(s.push(view(&p, pos, 101, 7, 6)), Push::Prepended(41));
            }
            if last > 123 {
                for pos in [41, 82, 123] {
                    assert_eq!(s.push(view(&p, pos, 101, 7, 6)), Push::Moved);
                }
                for pos in [164, 205] {
                    assert_eq!(s.push(view(&p, pos, 101, 7, 6)), Push::Appended(41));
                }
            }
            s.up = s.up.into_boxed_slice().into_vec();
            s.down = s.down.into_boxed_slice().into_vec();
            let want = expected(&p, 0, last, 101, 7, 6);
            assert_eq!(s.image(), want);
            assert_eq!(s.into_image_checked().unwrap(), (31, 101 + last, want));
        }
    }

    #[test]
    fn long_reversals_export_uneven_chunks_into_either_buffer() {
        let p = page(800, 31);
        // With 38 rows of overlap the transfers need nine and six chunks.
        // Both finish with a short one. Force growth on export.
        for grow_up in [false, true] {
            let mut s = ScrollStitcher::new(MAX_HEIGHT);
            let (start, end) = if grow_up { (5, 7) } else { (5, 10) };
            let positions: Vec<_> = if grow_up {
                (start..=end).chain((0..end).rev()).collect()
            } else {
                (0..=start).rev().chain(1..=end).collect()
            };
            for pos in positions {
                assert!(!s.push(view(&p, pos * 63, 101, 7, 6)).is_final());
            }
            assert_eq!((s.summary().rows_up, s.summary().rows_down), (start * 63, (end - start) * 63));
            s.up = s.up.into_boxed_slice().into_vec();
            s.down = s.down.into_boxed_slice().into_vec();
            assert_eq!(s.up.capacity() > s.down.capacity(), grow_up);
            let want = expected(&p, 0, end * 63, 101, 7, 6);
            assert_eq!(s.image(), want);
            assert_eq!(s.into_image_checked().unwrap(), (31, 101 + end * 63, want));
        }
    }

    #[test]
    fn merging_up_rows_preserves_pixels_across_the_two_chunk_cutoff() {
        // Three bytes per row make a reversed pixel distinguishable from a reversed row.
        let up = vec![10, 11, 12, 7, 8, 9, 4, 5, 6, 1, 2, 3];
        for chunk_rows in 1..=4 {
            let mut down = vec![90, 91, 92, 13, 14, 15];
            merge_up_rows(&mut down, 3, up.clone(), chunk_rows * 3, 3);
            assert_eq!(down, [90, 91, 92, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
        }
    }

    #[test]
    fn chunked_exports_preserve_odd_rows_headers_and_short_tails_in_either_buffer() {
        // Give every byte a distinct position, including the fixed rows.
        for rb in [1, 2, 3, 4, 7] {
            for rows in [5, 23, 24, 25] {
                let pixels: Vec<u8> = (0..(rows + 9) * rb).map(|i| i as u8).collect();
                for hd in 0..=3 {
                    let header = hd * rb;
                    let (top, rest) = pixels.split_at(header);
                    let (upper, lower) = rest.split_at(9 * rb);
                    let mut up = Vec::new();
                    append_reversed_rows(&mut up, upper, rb);
                    let down = [top, lower].concat();
                    for chunk in hd.max(1)..=rows {
                        let mut grown = up.clone();
                        merge_down_rows(&mut grown, header, down.clone(), chunk * rb, rb);
                        assert_eq!(grown, pixels);
                        let mut grown = down.clone();
                        merge_up_rows(&mut grown, header, up.clone(), chunk * rb, rb);
                        assert_eq!(grown, pixels);
                    }
                }
            }
        }
    }

    #[test]
    fn inserting_up_rows_handles_tails_shorter_than_equal_to_or_longer_than_the_strip() {
        for tail in 0..=5 {
            let mut down: Vec<u8> = (0..3 + tail * 3).collect();
            let mut want = vec![0, 1, 2, 30, 31, 32, 20, 21, 22, 10, 11, 12];
            want.extend_from_slice(&down[3..]);
            insert_up_rows(&mut down, 3, &[10, 11, 12, 20, 21, 22, 30, 31, 32], 3);
            assert_eq!(down, want);
        }
    }

    #[test]
    fn strip_reservation_defers_first_growth_without_counting_the_footer_twice() {
        let p = page(300, 32);
        for cap in [159, 160, MAX_HEIGHT] {
            let mut s = ScrollStitcher::new(cap);
            let mut first = view(&p, 0, 100, 8, 9);
            first.data = first.data.into_boxed_slice().into_vec();
            assert_eq!(s.push(first), Push::Started);
            assert_eq!(s.push(view(&p, 30, 100, 8, 9)), Push::Appended(30));
            let height = cap.min(160);
            assert!(s.down.capacity() < height * 32);
            let result = if cap <= 160 { Push::Capped(cap - 130) } else { Push::Appended(30) };
            assert_eq!(s.push(view(&p, 60, 100, 8, 9)), result);
            assert!(s.down.capacity() >= height * 32);
            assert_eq!(s.into_image_checked().unwrap(), (32, height, expected(&p, 0, height - 100, 100, 8, 9)));
        }
    }

    #[test]
    fn small_strips_reach_each_boundary_without_reserving_the_next_half() {
        let mut growth = StripGrowth::default();
        // With 64-row steps, no subdivision has room for a spare strip.
        for need in (864..=1376).step_by(64) {
            assert_eq!(growth.capacity(need, 64, MAX_OUTPUT_BYTES, false), need);
        }
        assert_eq!(growth.target, 1376);
    }

    #[test]
    fn fine_strips_keep_the_original_boundaries_across_step_changes() {
        let mut growth = StripGrowth::default();
        assert_eq!(growth.capacity(816, 16, MAX_OUTPUT_BYTES, false), 816);
        assert_eq!(growth.capacity(832, 16, MAX_OUTPUT_BYTES, false), 832);
        assert_eq!((growth.reservation_end, growth.pending, growth.target), (864, 912, 1008));
        // Changing step size does not restart the reservation or its budget.
        for (need, end, left) in [(856, 864, 5), (872, 912, 7), (896, 912, 6)] {
            assert_eq!(growth.capacity(need, 8, MAX_OUTPUT_BYTES, false), need);
            assert_eq!((growth.reservation_end, growth.remaining), (end, left));
        }
        assert_eq!(growth.capacity(928, 16, MAX_OUTPUT_BYTES, false), 928);
        assert_eq!((growth.reservation_end, growth.remaining), (960, 7));
    }

    #[test]
    fn first_spare_strips_use_one_share_of_the_full_growth_budget() {
        let mut growth = StripGrowth::default();
        assert_eq!(growth.capacity(2004, 4, 4096, false), 2004);
        assert_eq!((growth.reservation_end, growth.remaining), (2128, 7));
        // 31 strips left. Take three now, then four of the remaining 28.
        assert_eq!(growth.capacity(2008, 4, 4096, false), 2016);
        assert_eq!(growth.clone().capacity(2020, 4, 2022, true), 2020);
        assert_eq!(growth.capacity(2020, 4, 4096, false), 2032);
        assert_eq!(growth.remaining, 5);
    }

    #[test]
    fn fine_scroll_spreads_spare_strips_across_the_remaining_requests() {
        let p = page(350, 32);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        let mut first = view(&p, 0, 320, 5, 3);
        first.data = first.data.into_boxed_slice().into_vec();
        assert_eq!(s.push(first), Push::Started);
        // The first five requests are exact. Six strips then remain for
        // three requests, so the push at 334 needs no further growth.
        for (pos, capacity, left) in
            [(2, 322, 7), (4, 324, 6), (6, 326, 5), (8, 328, 4), (10, 330, 3), (12, 334, 2), (14, 334, 2)]
        {
            assert_eq!(s.push(view(&p, pos, 320, 5, 3)), Push::Appended(2));
            assert_eq!((s.down.capacity(), s.down_growth.remaining), (capacity * 32, left));
        }
        assert_eq!(s.into_image_checked().unwrap(), (32, 334, expected(&p, 0, 14, 320, 5, 3)));
    }

    #[test]
    fn fine_strips_finish_a_reservation_in_at_most_eight_growths() {
        let mut growth = StripGrowth::default();
        for need in (960..=1016).step_by(8) {
            assert_eq!(growth.capacity(need, 8, 2000, false), need);
            assert_eq!(growth.reservation_end, 1016);
        }
        assert_eq!(growth.remaining, 1);
        // Even one-byte requests reach the next reservation in bounded steps.
        let mut capacity = 1016;
        for _ in 0..8 {
            capacity = growth.capacity(capacity + 1, 1, 2000, false);
            if capacity == growth.reservation_end {
                break;
            }
        }
        assert_eq!(capacity, 1080);
        // Cloning a partially filled buffer need not preserve spare capacity.
        assert_eq!(growth.clone().capacity(1078, 1, 1079, true), 1079);
    }

    #[test]
    fn changing_strips_and_limits_cannot_extend_the_growth_budget() {
        for step in 1..=32 {
            let mut growth = StripGrowth::default();
            let mut capacity = growth.capacity(4096, step, 8192, false);
            let end = growth.reservation_end;
            assert_eq!(capacity, 4096);
            let mut limit = end;
            for i in 1..8 {
                let extra = (1 + (i * step) % 13).min(limit - capacity);
                if extra == 0 {
                    break;
                }
                let need = capacity + extra;
                limit = need.max(limit - 1);
                capacity = growth.capacity(need, extra, limit, true);
                assert!((need..=limit).contains(&capacity));
                assert_eq!(growth.reservation_end, end);
            }
            assert_eq!(capacity, limit);
        }
    }

    #[test]
    fn a_single_spare_strip_waits_until_requested() {
        let mut growth = StripGrowth::default();
        assert_eq!(growth.capacity(2000, 240, MAX_OUTPUT_BYTES, false), 2000);
        assert_eq!(growth.reservation_end, 2240);
        // A smaller step can now defer the spare strip at 2160 as well.
        let mut smaller = growth.clone();
        assert_eq!(smaller.capacity(2080, 80, MAX_OUTPUT_BYTES, false), 2080);
        assert_eq!(smaller.capacity(2160, 80, MAX_OUTPUT_BYTES, false), 2160);
        assert_eq!(smaller.capacity(2240, 80, MAX_OUTPUT_BYTES, false), 2240);
        assert_eq!(growth.capacity(2240, 240, MAX_OUTPUT_BYTES, false), 2240);
    }

    #[test]
    fn deferred_reservation_can_be_clipped_or_skipped() {
        let mut growth = StripGrowth::default();
        assert_eq!(growth.capacity(960, 8, 2000, false), 960);
        assert_eq!((growth.remaining, growth.reservation_end), (7, 1016));
        assert_eq!(growth.clone().capacity(962, 2, 966, true), 962);
        // The other end can consume part of the reservation, including
        // a partial strip. A growth must never round past the new limit.
        let mut clipped = growth.clone();
        assert_eq!(clipped.capacity(976, 8, 980, true), 976);
        assert_eq!(clipped.capacity(978, 2, 980, true), 978);
        assert_eq!(clipped.capacity(980, 2, 980, true), 980);
        let mut clipped = growth.clone();
        assert_eq!(clipped.capacity(992, 8, 1000, true), 992);
        assert_eq!(clipped.capacity(1000, 8, 1000, true), 1000);
        // A larger strip can skip the rest of a reservation. Defer the partial strip.
        assert_eq!(growth.capacity(1040, 80, 2000, true), 1040);
        assert_eq!(growth.capacity(1080, 40, 2000, true), 1080);
    }

    #[test]
    fn slowing_down_at_either_end_defers_rows_until_needed() {
        let p = page(400, 37);
        for upwards in [false, true] {
            let mut s = ScrollStitcher::new(MAX_HEIGHT);
            let frame = |distance| {
                let pos = if upwards { 206 - distance } else { distance };
                view(&p, pos, 160, 5, 3)
            };
            let mut first = frame(0);
            first.data.shrink_to_fit();
            assert_eq!(s.push(first), Push::Started);
            for distance in [64, 128, 192, 194, 196, 198] {
                let step = if distance <= 192 { 64 } else { 2 };
                let expected_push = if upwards { Push::Prepended(step) } else { Push::Appended(step) };
                assert_eq!(s.push(frame(distance)), expected_push);
            }
            let (buffer, growth) = if upwards { (&s.up, &s.up_growth) } else { (&s.down, &s.down_growth) };
            let end = growth.reservation_end;
            assert!(buffer.capacity() < end);
            let (lo, hi) = if upwards { (8, 206) } else { (0, 198) };
            assert_eq!(s.image(), expected(&p, lo, hi, 160, 5, 3));
            assert_eq!(s.push(frame(206)), if upwards { Push::Prepended(8) } else { Push::Appended(8) });
            let buffer = if upwards { &s.up } else { &s.down };
            assert_eq!(buffer.capacity(), buffer.len());
            assert_eq!(buffer.len() == end, upwards);
            assert_eq!(s.into_image_checked().unwrap(), (37, 366, expected(&p, 0, 206, 160, 5, 3)));
        }
    }

    #[test]
    fn pending_strips_respect_a_tighter_budget_and_changed_step() {
        let mut growth = StripGrowth::default();
        assert_eq!(growth.capacity(2560, 80, 3000, true), 2560);
        assert_eq!((growth.pending, growth.target), (2720, 2880));
        // The opposite end consumed space before this half was needed.
        let mut clipped = growth.clone();
        assert_eq!(clipped.capacity(2680, 40, 2700, true), 2680);
        assert_eq!(clipped.capacity(2700, 20, 2700, true), 2700);
        // With the original budget a larger strip can skip the boundary.
        assert_eq!(growth.capacity(2800, 160, 3000, true), 2800);
    }

    #[test]
    fn reversed_scroll_spends_part_of_the_pending_strip_budget() {
        let p = page(240, 32);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.max_bytes = 124 * 32;
        let mut first = view(&p, 100, 100, 8, 9);
        first.data = first.data.into_boxed_slice().into_vec();
        assert_eq!(s.push(first), Push::Started);
        for pos in [104, 108] {
            assert_eq!(s.push(view(&p, pos, 100, 8, 9)), Push::Appended(4));
        }
        // Neither four-row strip needs spare space. A reversal can still
        // consume some of the budget before the next reservation.
        assert_eq!(s.down.capacity(), 108 * 32);
        assert_eq!(s.down_growth.reservation_end, 108 * 32);
        assert_eq!(s.down_growth.pending, 116 * 32);
        assert_eq!(s.down_growth.target, 124 * 32);
        assert_eq!(s.push(view(&p, 94, 100, 8, 9)), Push::Prepended(6));
        assert_eq!(s.push(view(&p, 118, 100, 8, 9)), Push::Appended(10));
        assert_eq!(s.down.capacity(), 118 * 32);
        assert_eq!(s.image(), expected(&p, 94, 118, 100, 8, 9));
        assert_eq!(s.push(view(&p, 119, 100, 8, 9)), Push::TooLarge);
        assert_eq!(s.height(), 124);
        assert!(s.into_image_checked().is_none());
    }

    #[test]
    fn small_variable_strips_preserve_both_bands_across_a_reversal() {
        let p = page(240, 37);
        let mut s = ScrollStitcher::new(151);
        let mut low = 16;
        let mut high = 16;
        for pos in [16, 18, 22, 28, 32, 28, 24, 20, 16, 12, 8, 4, 0] {
            let mut f = view(&p, pos, 120, 7, 5);
            f.data.shrink_to_fit();
            let push = s.push(f);
            low = low.min(pos.max(1));
            high = high.max(pos);
            if pos == 0 {
                assert_eq!(push, Push::Capped(3));
            }
            assert_eq!(s.image(), expected(&p, low, high, 120, 7, 5));
        }
        assert_eq!(s.into_image_checked().unwrap(), (37, 151, expected(&p, 1, 32, 120, 7, 5)));
    }

    #[test]
    fn deferred_strip_rechecks_room_after_the_other_end_grows() {
        let p = page(400, 32);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.max_bytes = 220 * 32;
        let mut first = view(&p, 100, 100, 8, 9);
        first.data = first.data.into_boxed_slice().into_vec();
        assert_eq!(s.push(first), Push::Started);
        for pos in [130, 160, 190] {
            assert_eq!(s.push(view(&p, pos, 100, 8, 9)), Push::Appended(30));
        }
        assert_eq!(s.down_growth.target, 220 * 32);
        assert_eq!(s.down.capacity(), 190 * 32);
        for pos in [160, 130, 100] {
            assert_eq!(s.push(view(&p, pos, 100, 8, 9)), Push::Moved);
        }
        assert_eq!(s.push(view(&p, 85, 100, 8, 9)), Push::Prepended(15));
        for pos in [115, 145, 175] {
            assert_eq!(s.push(view(&p, pos, 100, 8, 9)), Push::Moved);
        }
        assert_eq!(s.push(view(&p, 205, 100, 8, 9)), Push::Appended(15));
        assert_eq!(s.down.capacity(), 205 * 32);
        assert_eq!(s.into_image_checked().unwrap(), (32, 220, expected(&p, 85, 205, 100, 8, 9)));
    }

    #[test]
    fn large_append_keeps_the_lowest_footer_across_the_split_threshold() {
        let p = page(320, 37);
        // With a five-row footer, 58 new rows leave exactly 58 rows to release.
        for take in [57, 58, 59, 65, 77] {
            let mut s = ScrollStitcher::new(121 + take);
            let mut first = view(&p, 0, 121, 7, 5);
            first.data = first.data.into_boxed_slice().into_vec();
            assert_eq!(s.push(first), Push::Started);
            let mut next = view(&p, 77, 121, 7, 5);
            *next.data.last_mut().unwrap() += 2;
            assert_eq!(s.push(next), Push::Capped(take));
            let mut want = expected(&p, 0, take, 121, 7, 5);
            *want.last_mut().unwrap() += 2;
            assert_eq!(s.image(), want);
            assert_eq!(s.into_image_checked().unwrap(), (37, 121 + take, want));
        }
    }

    #[test]
    fn large_prepends_keep_the_nearest_rows_and_highest_header_when_capped() {
        let p = page(320, 37);
        for (jumps, take) in [(1, 65), (2, 65), (2, 77)] {
            let added = 77 * (jumps - 1) + take;
            let mut s = ScrollStitcher::new(121 + added);
            assert_eq!(s.push(view(&p, 154, 121, 7, 5)), Push::Started);
            if jumps == 2 {
                assert_eq!(s.push(view(&p, 77, 121, 7, 5)), Push::Prepended(77));
            }
            let mut next = view(&p, 154 - 77 * jumps, 121, 7, 5);
            next.data[0] += 2;
            assert_eq!(s.push(next), Push::Capped(take));
            let mut want = expected(&p, 154 - added, 154, 121, 7, 5);
            want[0] += 2;
            assert_eq!(s.image(), want);
            assert_eq!(s.into_image_checked().unwrap(), (37, 121 + added, want));
        }
    }

    #[test]
    fn large_fixed_bands_leave_only_a_short_overlap_for_capped_jumps() {
        let p = page(300, 37);
        for (hd, ft, positions) in [(1, 40, [0, 64, 128]), (40, 1, [128, 64, 0])] {
            let mut s = ScrollStitcher::new(127 + 64 + 61);
            assert_eq!(s.push(view(&p, positions[0], 127, hd, ft)), Push::Started);
            let second = if hd == 1 { Push::Appended(64) } else { Push::Prepended(64) };
            assert_eq!(s.push(view(&p, positions[1], 127, hd, ft)), second);
            assert_eq!(s.push(view(&p, positions[2], 127, hd, ft)), Push::Capped(61));
            let from = if hd == 1 { 0 } else { 3 };
            let want = expected(&p, from, from + 125, 127, hd, ft);
            assert_eq!(s.into_image_checked().unwrap(), (37, 252, want));
        }
    }

    #[test]
    fn retaining_a_strip_preserves_whole_pixels_across_a_gap_before_the_footer() {
        let mut f = Frame::new(3, 7, 4, (0..84).collect()).unwrap();
        f.retain_strip(2, 2, 1);
        assert_eq!(f.height, 3);
        assert!(f.has_valid_layout());
        assert_eq!(f.data, (24..48).chain(72..84).collect::<Vec<_>>());
        f.retain_strip(0, 2, 0);
        assert_eq!(f.height, 2);
        assert!(f.has_valid_layout());
        assert_eq!(f.data, (24..48).collect::<Vec<_>>());
    }

    #[test]
    fn growing_both_ends_fits_the_last_strip_exactly() {
        let p = page(400, 32);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.max_bytes = 186 * 32;
        for pos in [100, 75, 100, 130, 100, 75, 55, 75, 100, 130, 141] {
            assert!(!s.push(view(&p, pos, 100, 8, 9)).is_final());
        }
        assert_eq!((s.summary().rows_up, s.summary().rows_down), (45, 41));
        assert_eq!(s.into_image_checked().unwrap(), (32, 186, expected(&p, 55, 141, 100, 8, 9)));
    }

    #[test]
    fn tight_buffers_grow_on_either_side_and_preserve_row_order() {
        let p = page(700, 33);
        for top in [270, 151, 150] {
            let mut s = ScrollStitcher::new(MAX_HEIGHT);
            s.push(view(&p, 300, 99, 9, 4));
            for pos in (top..300).rev().step_by(31).chain([top]) {
                s.push(view(&p, pos, 99, 9, 4));
            }
            assert_eq!(s.summary().rows_up, 300 - top);
            // Force both sides to need growth, including odd row counts.
            s.up = s.up.into_boxed_slice().into_vec();
            s.down = s.down.into_boxed_slice().into_vec();
            let want = expected(&p, top, 300, 99, 9, 4);
            assert_eq!(s.image(), want);
            assert_eq!(s.into_image_checked().unwrap(), (33, 399 - top, want));
        }
    }

    #[test]
    fn no_overlap_stops_and_keeps_the_stitch() {
        let p = page(600, 16);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 0, 100, 0, 0));
        s.push(view(&p, 40, 100, 0, 0));
        let before = s.image();
        // Skipped while it might still line up again…
        for n in 1..LOST_LIMIT {
            let r = s.push(view(&p, 400, 100, 0, 0));
            assert_eq!(r, Push::Lost(n));
            assert!(!r.is_final());
        }
        // …and only a run of LOST_LIMIT stops.
        let r = s.push(view(&p, 400, 100, 0, 0));
        assert_eq!(r, Push::NoOverlap);
        assert!(r.is_final());
        assert_eq!(s.image(), before);
        assert_eq!(s.height(), 140);
    }

    #[test]
    fn a_lost_frame_does_not_break_the_stitch() {
        let p = page(600, 16);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 0, 100, 0, 0));
        assert_eq!(s.push(view(&p, 30, 100, 0, 0)), Push::Appended(30));
        // A garbage frame (mid-redraw) in between…
        assert_eq!(s.push(view(&p, 500, 100, 0, 0)), Push::Lost(1));
        // …and the next good one lines up with the last kept frame.
        assert_eq!(s.push(view(&p, 70, 100, 0, 0)), Push::Appended(40));
        assert_eq!(s.image(), expected(&p, 0, 70, 100, 0, 0));
        // The run of lost frames was reset.
        assert_eq!(s.push(view(&p, 500, 100, 0, 0)), Push::Lost(1));
    }

    #[test]
    fn identical_consecutive_frames_never_end_the_session() {
        let p = page(300, 16);
        let f = view(&p, 0, 100, 0, 0);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        assert_eq!(s.push(f.clone()), Push::Started);
        for _ in 0..(LOST_LIMIT * 3) {
            let r = s.push(f.clone());
            assert_eq!(r, Push::Unchanged);
            assert!(!r.is_final());
        }
        assert!(!s.scrolled());
        assert_eq!((s.frames(), s.height()), (1, 100));
        // Scrolling afterwards still stitches.
        assert_eq!(s.push(view(&p, 25, 100, 0, 0)), Push::Appended(25));
        assert!(s.scrolled());
    }

    #[test]
    fn small_dynamic_changes_without_scrolling_are_unchanged() {
        let p = page(300, 16);
        let base = view(&p, 0, 100, 0, 0);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(base.clone());
        // An animated block (a spinner, a hover highlight) covering 12% of
        // the rows, in place: more than a caret, far less than a scroll.
        for frame in 1..6u8 {
            let mut f = base.clone();
            for y in 40..52 {
                for x in 2..10 {
                    f.data[y * 16 + x] = frame.wrapping_mul(37);
                }
            }
            let r = s.push(f);
            assert_eq!(r, Push::Unchanged, "frame {frame}");
            assert!(!r.is_final());
        }
        // A blinking caret on top of that, too.
        let mut caret = base.clone();
        caret.data[70 * 16 + 5] ^= 0xff;
        assert_eq!(s.push(caret), Push::Unchanged);
        assert_eq!((s.frames(), s.height()), (1, 100));
        assert_eq!(s.push(view(&p, 20, 100, 0, 0)), Push::Appended(20));
    }

    #[test]
    fn window_turning_active_before_scrolling_restarts_instead_of_stopping() {
        // The v0.6.1 bug: clicking into the chosen window (to focus it)
        // re-tints its sidebar/toolbar on every row; nothing lines up, and
        // the old stitcher answered NoOverlap on the 2nd frame, which ended
        // the session and saved the single frame.
        let p = page(400, 32);
        let tint = |mut f: Frame, v: u8| {
            for y in 0..f.height {
                f.data[y * f.width..y * f.width + 6].fill(v);
            }
            f
        };
        let inactive = tint(view(&p, 0, 100, 0, 0), 200);
        let active = tint(view(&p, 0, 100, 0, 0), 90);
        assert_eq!(find_offset(&inactive, &active), None);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(inactive);
        let r = s.push(active.clone());
        assert_eq!(r, Push::Restarted);
        assert!(!r.is_final());
        assert!(!s.scrolled());
        assert_eq!(s.image(), active.data);
        // Then the user scrolls the (now active) window: it stitches.
        assert_eq!(s.push(tint(view(&p, 30, 100, 0, 0), 90)), Push::Appended(30));
        assert_eq!(s.height(), 130);
        // Never NoOverlap before a scroll, however many changes come.
        let mut t = ScrollStitcher::new(MAX_HEIGHT);
        t.push(view(&p, 0, 100, 0, 0));
        for i in 0..(LOST_LIMIT * 2) {
            let r = t.push(view(&p, 200 + (i % 2) * 100, 100, 0, 0));
            assert!(!r.is_final(), "{r:?}");
        }
    }

    #[test]
    fn blank_frames_do_not_match_anything() {
        let blank = Frame::new(8, 60, 1, vec![255; 480]).unwrap();
        let mut other = blank.clone();
        other.data[..8 * 20].fill(0);
        // Only blank rows line up at every shift: no evidence, no match.
        assert_eq!(find_offset(&blank, &other), None);
    }

    #[test]
    fn height_is_capped() {
        let p = page(800, 8);
        let mut s = ScrollStitcher::new(180);
        s.push(view(&p, 0, 100, 0, 0));
        assert_eq!(s.push(view(&p, 50, 100, 0, 0)), Push::Appended(50));
        let r = s.push(view(&p, 100, 100, 0, 0));
        assert_eq!(r, Push::Capped(30));
        assert!(r.is_final());
        assert_eq!(s.height(), 180);
        assert_eq!(s.image(), expected(&p, 0, 100, 100, 0, 0)[..180 * 8]);
    }

    #[test]
    fn colour_blocks_match_rgb_sums_at_every_length_and_alignment() {
        let mut bytes = [0u8; BLOCK_PIXELS * 4 + 15];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = (i * 73 + i / 7) as u8;
        }
        for offset in 0..16 {
            for pixels in 1..=BLOCK_PIXELS {
                let block = &bytes[offset..offset + pixels * 4];
                let expected: u32 = block.chunks_exact(4).flat_map(|p| &p[..3]).map(|&v| u32::from(v)).sum();
                assert_eq!(colour_words(block), expected, "portable offset={offset} pixels={pixels}");
                assert_eq!(colour_block(block), expected, "offset={offset} pixels={pixels}");
            }
        }
    }

    #[test]
    fn colour_blocks_ignore_alpha_even_in_partial_vectors() {
        let mut bytes = [255u8; BLOCK_PIXELS * 4];
        for (i, pixel) in bytes.chunks_exact_mut(4).enumerate() {
            pixel[3] = (i * 41) as u8;
        }
        for pixels in 1..=BLOCK_PIXELS {
            let block = &bytes[..pixels * 4];
            let white = pixels as u32 * 3 * 255;
            assert_eq!(colour_words(block), white);
            assert_eq!(colour_block(block), white);
        }
    }

    #[test]
    fn tiled_means_round_every_possible_short_rgb_sum() {
        for pixels in 1..=SHORT_CELL_PIXELS {
            let mut bytes = [0; SHORT_CELL_PIXELS * 4];
            let cell = &mut bytes[..pixels * 4];
            for (i, pixel) in cell.chunks_exact_mut(4).enumerate() {
                pixel[3] = (i * 41 + 17) as u8;
            }
            let n = pixels * 3;
            // Fill one RGB channel at a time, skipping alpha. This visits
            // both sides of every rounding boundary, including exact ties.
            for sum in 0..=n * 255 {
                if sum > 0 {
                    let channel = (sum - 1) / 255;
                    cell[channel + channel / 3] += 1;
                }
                assert_eq!(tiled_means(cell, pixels), [((sum + n / 2) / n) as u8], "pixels={pixels} sum={sum}");
            }
        }
    }

    #[test]
    fn bgra_signatures_round_at_the_threshold_for_every_short_cell_split() {
        // Hit the last sum rounding to zero and the first rounding to one
        // in adjacent rows. Include the first width on the shared loop.
        for width in CELLS + 1..=CELLS * SHORT_CELL_PIXELS + 1 {
            let mut data = vec![0; 2 * width * 4];
            for pixel in data.chunks_exact_mut(4) {
                pixel[3] = 255; // alpha must not affect the mean
            }
            for c in 0..CELLS {
                let left = c * width / CELLS;
                let right = (c + 1) * width / CELLS;
                let threshold = ((right - left) * 3).div_ceil(2) as u8;
                data[left * 4] = threshold - 1;
                data[(width + left) * 4] = threshold;
            }
            let sig = Sig::of(&Frame::new(width, 2, 4, data).unwrap());
            assert_eq!(sig.row(0), &[0; CELLS], "width={width}");
            assert_eq!(sig.row(1), &[1; CELLS], "width={width}");
        }
    }

    #[test]
    fn signatures_match_scalar_means_for_all_formats_and_cell_boundaries() {
        let short = CELLS * SHORT_CELL_PIXELS;
        // 5440 is exactly 85 pixels per BGRA cell, the vector block limit.
        // The next width takes the chunked fallback path.
        let widths = [
            1, 7, 63, 64, 65, 127, 129, 192, 1281, 1366, 5440, 5441, 5568, 5632, 10880, 16320, 16383, 16384, 16385,
            32769,
        ];
        let boundaries = (1..=SHORT_CELL_PIXELS).flat_map(|pixels| {
            let width = pixels * CELLS;
            [width - 1, width, width + 1, width + CELLS / 2]
        });
        for width in widths.into_iter().chain(boundaries).chain([short + CELLS]) {
            for bpp in 1..=4 {
                let row = width * bpp;
                let mut data = vec![255; row * 3];
                for (i, v) in data[row..].iter_mut().enumerate() {
                    *v = ((i * 73 + i / 7) % 256) as u8;
                }
                let frame = Frame::new(width, 3, bpp, data).unwrap();
                let sig = Sig::of(&frame);
                let cells = width.min(CELLS);
                for y in 0..frame.height {
                    for c in 0..cells {
                        let (left, right) = (c * width / cells, (c + 1) * width / cells);
                        let mut sum = 0;
                        let mut count = 0;
                        for x in left..right {
                            for channel in 0..bpp.min(3) {
                                sum += usize::from(frame.data[y * row + x * bpp + channel]);
                                count += 1;
                            }
                        }
                        let mean = ((sum + count / 2) / count) as u8;
                        assert_eq!(sig.row(y)[c], mean, "width={width} bpp={bpp} y={y} c={c}");
                    }
                }
            }
        }
    }

    #[test]
    fn byte_differences_match_scalar_tolerance_for_all_pairs() {
        let values: Vec<u8> = (0..=u8::MAX).collect();
        for a in 0..=u8::MAX {
            let row = [a; CELLS];
            for chunk in values.chunks(CELLS) {
                let mut bad = 0;
                for (i, &b) in chunk.iter().enumerate() {
                    let equal = a.abs_diff(b) <= CELL_TOLERANCE;
                    assert_eq!(same(a, b), equal);
                    bad += usize::from(!equal);
                    assert_eq!(differences(&row[..=i], &chunk[..=i]), bad, "a={a} b={b}");
                }
            }
        }
    }

    #[test]
    fn fixed_dividers_are_ignored_even_when_their_pixels_differ_at_the_matched_offset() {
        let fixed = [0, 3, 27, 28, 55, 58, 62];
        for width in [CELLS - 1, CELLS] {
            let p = page(160, width);
            let frame = |at| {
                let mut f = view(&p, at, 113, 0, 0);
                for (y, row) in f.data.chunks_exact_mut(width).enumerate() {
                    for c in fixed {
                        row[c] = (y * 23) as u8;
                    }
                }
                f
            };
            for (from, to, expected) in [(0, 17, Push::Appended(17)), (17, 0, Push::Prepended(17))] {
                let mut s = ScrollStitcher::new(MAX_HEIGHT);
                assert_eq!(s.push(frame(from)), Push::Started);
                let mut next = frame(to);
                next.data[51 * width + 10] ^= 128; // One genuinely changed active cell.
                assert_eq!(s.push(next), expected);
                let info = s.last_match().unwrap();
                assert_eq!(info.fixed_cells, fixed.len());
                assert!(info.mismatch.unwrap() > 0.0);
            }
        }
    }

    fn score_selected<'a>(a: &'a Sig, b: &'a Sig, cols: &'a [usize], mask: &'a [u8; CELLS]) -> Cmp<'a> {
        Cmp { a, b, cols, mask, plain_a: vec![false; a.height], plain_b: vec![false; b.height] }
    }

    #[test]
    fn sparse_budget_keeps_ties_and_stops_on_the_first_excess_mismatch() {
        let possible = 100 * CELLS;
        assert_eq!(mismatch_budget(possible, None), 384);
        assert_eq!(mismatch_budget(possible, Some(MATCH_TOLERANCE)), 384);
        let tied = 3.0 / possible as f64;
        assert!(mismatch_budget(possible, Some(tied - TIE_EPSILON / 2.0)) >= 3);

        let a = Sig { height: 100, cells: CELLS, data: vec![0; possible] };
        let mut b = a.clone();
        for y in [0, 7, 14] {
            b.data[y * CELLS..y * CELLS + 2].fill(CELL_TOLERANCE + 1);
        }
        let cols: Vec<_> = (0..CELLS).collect();
        let cmp = score_selected(&a, &b, &cols, &[1; CELLS]);
        let allowed = mismatch_budget(possible, Some(tied));
        let mut visited = 0;
        let sample = (0..a.height).step_by(7).map(|y| (y, y)).inspect(|_| visited += 1);
        assert!(cmp.score(sample, allowed).is_none());
        assert_eq!(visited, allowed / 2 + 1);
    }

    #[test]
    fn scores_count_only_selected_columns_with_or_without_gaps() {
        let a = Sig { height: 1, cells: 8, data: vec![0, 30, 60, 90, 120, 150, 180, 210] };
        let b = Sig { height: 1, cells: 8, data: vec![7, 36, 50, 91, 128, 150, 173, 215] };
        for mask in 1..=u8::MAX {
            let cols: Vec<usize> = (0..a.cells).filter(|c| mask & (1 << c) != 0).collect();
            let active = std::array::from_fn(|c| u8::from(cols.contains(&c)));
            let cmp = score_selected(&a, &b, &cols, &active);
            let expected = cols.iter().filter(|&&c| a.data[c].abs_diff(b.data[c]) > CELL_TOLERANCE).count();
            let score = cmp.score(std::iter::once((0, 0)), usize::MAX).unwrap();
            assert_eq!((score.bad, score.total), (expected, cols.len()), "mask={mask}");
            assert_eq!(cmp.score(std::iter::once((0, 0)), 0).is_some(), expected == 0);
        }
    }

    #[test]
    fn gapped_scores_match_selected_cells_across_the_full_row_boundary() {
        for cells in [CELLS - 1, CELLS] {
            let a = Sig { height: 3, cells, data: (0..3 * cells).map(|i| (i * 37) as u8).collect() };
            let mut b = a.clone();
            for (i, v) in b.data.iter_mut().enumerate() {
                let delta = CELL_TOLERANCE + (i % 2) as u8;
                *v = if *v < 128 { *v + delta } else { *v - delta };
            }
            for gap in 1..cells - 1 {
                for stride in [1, 2, 7, cells - 1] {
                    let cols: Vec<_> = (0..cells).step_by(stride).filter(|&c| c != gap).collect();
                    let active = std::array::from_fn(|c| u8::from(cols.contains(&c)));
                    let cmp = score_selected(&a, &b, &cols, &active);
                    let mut bad = 0;
                    let mut info = 0;
                    for y in 0..3 {
                        let n = cols.iter().filter(|&&c| a.row(y)[c].abs_diff(b.row(y)[c]) > CELL_TOLERANCE).count();
                        bad += n;
                        info += usize::from(n * 8 <= cols.len());
                    }
                    let pairs = (0..3).map(|y| (y, y));
                    let s = cmp.score(pairs.clone(), usize::MAX).unwrap();
                    assert_eq!((s.bad, s.total, s.info), (bad, 3 * cols.len(), info), "{cells} {gap} {stride}");
                    assert_eq!(cmp.score(pairs, 0).is_some(), bad == 0);
                }
            }
        }
    }

    #[test]
    fn in_place_counts_cross_batches_and_exclude_remembered_bands() {
        for height in [254, 255, 256, 271, 509, 510, 511, 8501] {
            for cells in [1, 17, CELLS] {
                let a = Sig { height, cells, data: vec![0; height * cells] };
                let mut b = Sig { height, cells, data: vec![CELL_TOLERANCE; height * cells] };
                for (y, row) in b.data.chunks_exact_mut(cells).enumerate() {
                    if !(9..height - 7).contains(&y) {
                        row.fill(CELL_TOLERANCE + 1);
                    } else if y != 255 {
                        row[0] += 1;
                    }
                }
                let changes = in_place_changes(&a, &b, Some((9, 7)));
                // Row 255 is unchanged only when it falls inside the band.
                let middle = height - 16 - usize::from(255 < height - 7);
                assert_eq!(changes.rows, middle + 16);
                assert_eq!(changes.cells, middle + 16 * cells);
                assert_eq!(changes.by_column[0], middle);
                assert_eq!(&changes.by_column[1..], &[0; CELLS - 1]);
            }
        }
    }

    #[test]
    fn fixed_columns_include_the_exact_threshold_and_count_late_changes() {
        // Three changed rows leave exactly 97% identical at height 100.
        // The last row decides whether the third column is still fixed.
        for (height, fixed) in [(99, 1), (100, 2), (101, 2)] {
            let a = Frame::new(4, height, 1, vec![0; 4 * height]).unwrap();
            let mut b = a.clone();
            for (y, row) in b.data.chunks_exact_mut(4).enumerate() {
                row[0] = CELL_TOLERANCE;
                if y >= height - 3 {
                    row[1] = CELL_TOLERANCE + 1;
                }
                if y >= height - 4 {
                    row[2] = CELL_TOLERANCE + 1;
                }
                row[3] = 255; // Avoid fixed top and bottom bands.
            }
            let (_, info) = match_sigs(&Sig::of(&a), &Sig::of(&b), None, None);
            assert_eq!(info.fixed_cells, fixed, "height={height}");
        }
    }

    #[test]
    fn capped_scroll_keeps_the_latest_footer_and_reuses_the_downward_image() {
        let p = page(400, 32);
        let mut s = ScrollStitcher::new(123);
        let first = view(&p, 0, 101, 10, 10);
        let original = first.data.as_ptr();
        assert_eq!(s.push(first), Push::Started);
        assert_eq!(s.down.as_ptr(), original);
        let mut next = view(&p, 43, 101, 10, 10);
        // Within matching tolerance, but distinguishable in the exported bytes.
        *next.data.last_mut().unwrap() += 2;
        assert_eq!(s.push(next), Push::Capped(22));
        let mut want = expected(&p, 0, 22, 101, 10, 10);
        *want.last_mut().unwrap() += 2;
        assert_eq!(s.image(), want);
        assert_eq!(s.summary().rows_down, 22);
        let buffer = s.down.as_ptr();
        let (_, _, pixels) = s.into_image_checked().unwrap();
        assert_eq!(pixels.as_ptr(), buffer);
        assert_eq!(pixels, want);
    }

    #[test]
    fn capped_reverse_scroll_keeps_the_highest_header_and_lowest_footer() {
        let p = page(400, 32);
        let mut s = ScrollStitcher::new(139);
        assert_eq!(s.push(view(&p, 100, 101, 10, 10)), Push::Started);
        let mut lower = view(&p, 126, 101, 10, 10);
        *lower.data.last_mut().unwrap() += 2;
        assert_eq!(s.push(lower), Push::Appended(26));
        let mut higher = view(&p, 79, 101, 10, 10);
        higher.data[0] += 3;
        assert_eq!(s.push(higher), Push::Capped(12));
        let mut want = expected(&p, 88, 126, 101, 10, 10);
        want[0] += 3;
        *want.last_mut().unwrap() += 2;
        assert_eq!((s.summary().rows_up, s.summary().rows_down), (12, 26));
        assert_eq!(s.image(), want);
        assert_eq!(s.into_image_checked().unwrap(), (32, 139, want));
    }

    #[test]
    fn invalid_frame_layout_is_rejected_before_matching_or_reusing_pixels() {
        let valid = Frame::new(8, 20, 4, vec![17; 640]).unwrap();
        let mut short = valid.clone();
        short.data.truncate(512); // Still a whole number of rows.
        let mut extra = valid.clone();
        extra.data.push(0);
        let overflow = Frame { width: usize::MAX, ..valid.clone() };
        let zero_stride = Frame { bpp: 0, ..valid.clone() };
        for bad in [short, extra, overflow, zero_stride] {
            assert_eq!(find_offset(&valid, &bad), None);
            assert_eq!(find_offset(&bad, &bad), None);
            let mut s = ScrollStitcher::new(MAX_HEIGHT);
            assert_eq!(s.push(bad.clone()), Push::Mismatch);
            assert_eq!((s.frames(), s.height()), (0, 0));
            assert_eq!(s.push(valid.clone()), Push::Started);
            assert_eq!(s.push(bad), Push::Mismatch);
            assert_eq!(s.push(valid.clone()), Push::Unchanged);
            assert_eq!(s.summary().mismatched, 2);
            assert_eq!(s.into_image_checked().unwrap(), (8, 20, valid.data.clone()));
        }
    }

    #[test]
    fn wide_rgba_strips_keep_pixels_across_uniform_uneven_and_fallback_widths() {
        // Cross uniform, uneven and shared-loop boundaries in both directions.
        for width in [1919, 1920, 1921, 2047, 2048, 2049, 2113, 2303, 2304, 2305, 2496, 2559, 2560, 2561] {
            let row = width * 4;
            // Keep texture at cell scale so averaging a wide cell cannot
            // turn distinct rows into the same nearly flat signature.
            let mut pixels = Vec::with_capacity(64 * row);
            for line in page(64, CELLS) {
                for x in 0..width {
                    let g = line[x * CELLS / width];
                    pixels.extend_from_slice(&[g, g / 2, g.saturating_add(32), x as u8]);
                }
            }
            let view = |y: usize| Frame::new(width, 40, 4, pixels[y * row..(y + 40) * row].to_vec()).unwrap();
            let mut s = ScrollStitcher::new(MAX_HEIGHT);
            assert_eq!(s.push(view(12)), Push::Started);
            assert_eq!(s.push(view(0)), Push::Prepended(12), "width={width}");
            assert_eq!(s.push_hinted(view(24), hint(24.0)), Push::Appended(12), "width={width}");
            let (w, h, data) = s.into_image_checked().unwrap();
            assert_eq!((w, h), (width, 64));
            assert!(data == pixels, "width={width}");
        }
    }

    #[test]
    fn rgba_frames_and_mismatches() {
        let p = page(300, 10);
        let rgba = |f: Frame| {
            let data = f.data.iter().flat_map(|&g| [g, g / 2, 255 - g, 255]).collect();
            Frame::new(f.width, f.height, 4, data).unwrap()
        };
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(rgba(view(&p, 0, 80, 0, 0)));
        assert_eq!(s.push(rgba(view(&p, 33, 80, 0, 0))), Push::Appended(33));
        assert_eq!(s.push(view(&p, 40, 80, 0, 0)), Push::Mismatch);
        let (w, h, px) = s.into_image();
        assert_eq!((w, h, px.len()), (10, 113, 10 * 113 * 4));
        assert!(Frame::new(3, 3, 4, vec![0; 5]).is_none());
    }

    #[test]
    fn output_budget_is_checked_before_final_image_allocation() {
        assert!(output_size_fits(8192, 16384, 4));
        assert!(!output_size_fits(8192, 16385, 4));
        assert!(!output_size_fits(0, 1, 4));
        assert!(!output_size_fits(10, 10, 0));
        assert!(!output_size_fits(16_384, 20_000, 4));
        assert!(!output_size_fits(usize::MAX, 2, 4));
        assert!(!output_size_fits(usize::MAX / 2, 2, 4));
        assert!(Frame::new(usize::MAX, 2, 4, Vec::new()).is_none());
        assert!(Frame::new(usize::MAX / 2, 2, 4, Vec::new()).is_none());
        assert!(ScrollStitcher::new(MAX_HEIGHT).into_image_checked().is_none());
    }

    #[test]
    fn byte_limit_rejects_growth_in_either_direction_without_partial_export() {
        let p = page(400, 8);
        for next in [50, 150] {
            let mut s = ScrollStitcher::new(MAX_HEIGHT);
            s.max_bytes = 149 * 8;
            s.push(view(&p, 100, 100, 0, 0));
            assert_eq!(s.push(view(&p, next, 100, 0, 0)), Push::TooLarge);
            assert_eq!(s.height(), 100);
            assert_eq!(s.frames(), 1);
            assert_eq!(s.push(view(&p, 100, 100, 0, 0)), Push::TooLarge);
            assert!(s.into_image_checked().is_none());
        }
    }

    #[test]
    fn checked_export_respects_exact_budget_and_caps_the_first_frame() {
        let p = page(240, 8);
        let mut s = ScrollStitcher::new(usize::MAX);
        s.max_bytes = 150 * 8;
        s.push(view(&p, 0, 100, 0, 0));
        assert_eq!(s.push(view(&p, 50, 100, 0, 0)), Push::Appended(50));
        assert_eq!(s.into_image_checked().unwrap(), (8, 150, p[..150].concat()));

        let mut s = ScrollStitcher::new(70);
        assert_eq!(s.push(view(&p, 0, 100, 0, 0)), Push::Capped(70));
        assert_eq!(s.into_image_checked().unwrap(), (8, 70, p[..70].concat()));

        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.max_bytes = 799;
        assert_eq!(s.push(view(&p, 0, 100, 0, 0)), Push::TooLarge);
        assert!(s.into_image_checked().is_none());
    }

    #[test]
    fn match_info_and_summary_describe_the_session() {
        let p = page(400, 32);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 0, 100, 12, 8));
        s.push(view(&p, 30, 100, 12, 8));
        let m = *s.last_match().unwrap();
        assert_eq!((m.dy, m.header), (Some(30), 12));
        // A blank page row right above the input bar is the same in both
        // frames too; it may count as footer (harmless: it is shown once).
        assert!((8..=9).contains(&m.footer));
        assert!(m.to_string().starts_with("dy=30 header=12 footer="));
        s.push(view(&p, 30, 100, 12, 8));
        let sum = s.summary();
        assert_eq!((sum.pushed, sum.appended, sum.unchanged, sum.height), (3, 1, 1, 130));
        assert!(sum.to_string().contains("1 appended"));
    }

    /// `page` rows repeating every `period` rows (a list of identical items).
    fn periodic_page(height: usize, width: usize, period: usize) -> Vec<Vec<u8>> {
        let one = page(period, width);
        (0..height).map(|y| one[y % period].clone()).collect()
    }

    fn hint(dy: f64) -> Option<ScrollHint> {
        Some(ScrollHint { dy, precise: true })
    }

    #[test]
    fn hint_window_bounds() {
        let w = HintWindow::new(80.0, true, 500).unwrap();
        assert_eq!(w, HintWindow { sign: 1, lo: 36, hi: 176 });
        assert!(w.contains(80) && w.contains(36) && !w.contains(35) && !w.contains(-80));
        assert_eq!(w.shifts_near(80.0).take(5).collect::<Vec<_>>(), [80, 79, 81, 78, 82]);
        let mut all = w.shifts_near(80.0).map(|n| n.unsigned_abs()).collect::<Vec<_>>();
        all.sort_unstable();
        assert_eq!(all, (36..=176).collect::<Vec<_>>());
        let w = HintWindow::new(-10.0, true, 500).unwrap();
        assert_eq!(w, HintWindow { sign: -1, lo: 1, hi: 36 });
        assert_eq!(w.shifts_near(-10.0).take(5).collect::<Vec<_>>(), [-10, -9, -11, -8, -12]);
        assert_eq!(w.shifts_near(-10.0).count(), 36);
        // Clamped to what the frame allows; beyond it, no window.
        assert_eq!(HintWindow::new(100.0, true, 60).unwrap().hi, 60);
        assert_eq!(HintWindow::new(400.0, true, 60), None);
        // Too small to say anything.
        assert_eq!(HintWindow::new(1.5, true, 500), None);
        assert_eq!(HintWindow::new(0.0, false, 500), None);
        // Line-based: direction only.
        assert_eq!(HintWindow::new(-3.0, false, 90), Some(HintWindow { sign: -1, lo: 1, hi: 90 }));
    }

    #[test]
    fn shift_candidate_bound_matches_unvisited_window() {
        let w = HintWindow { sign: -1, lo: 1, hi: 6 };
        let mut shifts = w.shifts_near(-4.0);
        let mut seen = Vec::new();
        while let Some(dy) = shifts.next_shift() {
            seen.push(dy);
            let actual = (w.lo..=w.hi)
                .map(|distance| distance as isize * w.sign)
                .filter(|candidate| !seen.contains(candidate))
                .map(|candidate| 100usize - candidate.unsigned_abs())
                .max()
                .unwrap_or(0);
            assert_eq!(shifts.max_remaining_overlap(100), actual);
        }
        assert_eq!(seen, [-4, -3, -5, -2, -6, -1]);
        assert_eq!(AllShifts::new(0).max_remaining_overlap(100), 0);
    }

    #[test]
    fn hints_from_wheel_deltas() {
        use crate::scroll_trigger::WheelDelta;
        // Fingers up on a trackpad (natural): deltaY < 0, the view moves down
        // the page: dy > 0, in pixels at 2×.
        let d = WheelDelta { delta_y: -12.5, precise: true, events: 3 };
        assert_eq!(ScrollHint::from_wheel(&d, 2.0), Some(ScrollHint { dy: 25.0, precise: true }));
        let d = WheelDelta { delta_y: 2.0, precise: false, events: 1 };
        assert_eq!(ScrollHint::from_wheel(&d, 2.0), Some(ScrollHint { dy: -2.0, precise: false }));
        assert_eq!(ScrollHint::from_wheel(&WheelDelta::default(), 2.0), None);
    }

    #[test]
    fn calibration_learns_gain_and_flips_when_hints_point_the_other_way() {
        let mut c = Calibration::default();
        let h = ScrollHint { dy: 20.0, precise: true };
        for _ in 0..3 {
            c.learn(&h, 40);
        }
        assert!(c.trusted());
        assert!(c.gain > 1.5 && c.gain < 2.0, "{c:?}");
        assert!(c.expect(&h) > 30.0);
        // Hints the other way round from the start: flips after two.
        let mut c = Calibration::default();
        c.learn(&h, -20);
        assert_eq!(c.orientation, 1.0);
        c.learn(&h, -20);
        assert_eq!((c.orientation, c.agree, c.disagree), (-1.0, 0, 0));
        assert!(c.expect(&h) < 0.0);
        // Tiny precise hints and no shift teach nothing.
        c.learn(&ScrollHint { dy: 1.0, precise: true }, 5);
        c.learn(&h, 0);
        assert_eq!((c.agree, c.disagree), (0, 0));
    }

    #[test]
    fn only_weak_matches_against_a_trusted_hint_are_implausible() {
        let h = ScrollHint { dy: 60.0, precise: true };
        let fresh = Calibration::default();
        let trusted = Calibration { agree: 5, ..Calibration::default() };
        // Untrusted: anything goes.
        assert!(plausible(&fresh, &h, -60, 0.05, false));
        // Trusted, against the hint, weak: rejected once, not twice in a row.
        assert!(!plausible(&trusted, &h, -60, 0.05, false));
        assert!(plausible(&trusted, &h, -60, 0.05, true));
        // A clean match always wins.
        assert!(plausible(&trusted, &h, -60, 0.0, false));
        // With the hint, or a small hint: fine.
        assert!(plausible(&trusted, &h, 120, 0.05, false));
        assert!(plausible(&trusted, &ScrollHint { dy: 8.0, precise: true }, -8, 0.05, false));
        // Line-based hints are clear by direction.
        assert!(!plausible(&trusted, &ScrollHint { dy: 3.0, precise: false }, -8, 0.05, false));
    }

    #[test]
    fn a_hint_picks_the_scrolled_shift_in_repeating_content() {
        let p = periodic_page(600, 32, 64);
        // Without a hint the smallest shift that lines up wins (16, not 80).
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 0, 200, 0, 0));
        assert_eq!(s.push(view(&p, 80, 200, 0, 0)), Push::Appended(16));
        // With the hint, the 80 the user scrolled.
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push_hinted(view(&p, 0, 200, 0, 0), None);
        assert_eq!(s.push_hinted(view(&p, 80, 200, 0, 0), hint(80.0)), Push::Appended(80));
        let m = s.last_match().unwrap();
        assert_eq!(m.hint, Some((80, HintUse::Window)));
        assert!(m.to_string().contains("hint=80 (matched in window)"));
        assert_eq!(s.image(), expected(&p, 0, 80, 200, 0, 0));
        assert_eq!((s.summary().hinted, s.summary().hint_window), (1, 1));
    }

    #[test]
    fn full_search_prefers_a_perfect_overlap_and_retries_with_noise() {
        for reverse in [false, true] {
            for repeating in [true, false] {
                let p = if repeating { periodic_page(300, 32, 64) } else { page(300, 32) };
                let first = view(&p, 0, 200, 0, 0);
                let mut later = view(&p, 80, 200, 0, 0);
                // In repeating content, spoil the longer overlaps at +16
                // and -48 but leave +80 perfect. On a unique page, spoil
                // the first active cell of the only viable overlap.
                let row = if repeating { 120 } else { 0 };
                later.data[row * 32] ^= 128;
                let (a, b, dy) = if reverse { (later, first, -80) } else { (first, later, 80) };
                let (off, info) = match_sigs(&Sig::of(&a), &Sig::of(&b), None, None);
                assert_eq!(off.unwrap().dy, dy);
                assert_eq!(info.mismatch.unwrap() == 0.0, repeating);
            }
        }
    }

    #[test]
    fn full_search_keeps_the_first_direction_on_a_perfect_tie() {
        let p = periodic_page(201, 32, 2);
        let a = view(&p, 0, 200, 0, 0);
        let b = view(&p, 1, 200, 0, 0);
        assert_eq!(find_offset(&a, &b).unwrap().dy, 1);
    }

    #[test]
    fn a_later_noisy_overlap_can_beat_the_first_match_in_both_directions() {
        let p = periodic_page(300, 32, 64);
        let first = view(&p, 0, 176, 0, 0);
        let mut later = view(&p, 80, 176, 0, 0);
        // The 16-row shift includes both marks. The 80-row shift still
        // has one mismatch on a sampled row, but wins despite less overlap.
        later.data[70 * 32] ^= 128;
        for byte in &mut later.data[126 * 32..126 * 32 + 4] {
            *byte ^= 128;
        }
        for (a, b, dy) in [(&first, &later, 80), (&later, &first, -80)] {
            let (off, info) = match_sigs(&Sig::of(a), &Sig::of(b), None, None);
            assert_eq!(off.unwrap().dy, dy);
            assert!(info.mismatch.unwrap() > 0.0);
        }
    }

    #[test]
    fn fewer_bad_cells_on_a_short_overlap_can_still_lose() {
        let p = periodic_page(220, 32, 120);
        let first = view(&p, 0, 180, 0, 0);
        let mut later = view(&p, 16, 180, 0, 0);
        // +16 has five bad cells. -104 has four, but less than half
        // as much overlap. A capped search must retry to find +16.
        later.data[20 * 32] ^= 128;
        for byte in &mut later.data[110 * 32..110 * 32 + 4] {
            *byte ^= 128;
        }
        for (a, b, dy) in [(&first, &later, 16), (&later, &first, -16)] {
            let (off, info) = match_sigs(&Sig::of(a), &Sig::of(b), None, None);
            assert_eq!(off.unwrap().dy, dy);
            assert!(info.mismatch.unwrap() > 0.0);
        }
    }

    #[test]
    fn hint_window_keeps_searching_after_a_center_match() {
        let p = periodic_page(600, 32, 2);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 0, 200, 0, 0));
        let mut later = view(&p, 80, 200, 0, 0);
        for row in later.data.chunks_exact_mut(32).skip(122) {
            for byte in row {
                *byte = byte.wrapping_add(37);
            }
        }
        assert_eq!(s.push_hinted(later, hint(80.0)), Push::Appended(78));
        assert_eq!(s.last_match().unwrap().hint, Some((80, HintUse::Window)));
    }

    #[test]
    fn a_single_bad_cell_in_the_extra_overlap_cannot_beat_a_perfect_hint() {
        let p = periodic_page(600, 32, 2);
        for sign in [1, -1] {
            let mut first = view(&p, 0, 200, 0, 0);
            let mut later = view(&p, 80, 200, 0, 0);
            // A shift of 78 gains two rows but includes this one bad cell.
            later.data[120 * 32] ^= 128;
            for byte in &mut later.data[122 * 32..] {
                *byte = byte.wrapping_add(37);
            }
            if sign < 0 {
                reverse_rows(&mut first.data, 32);
                reverse_rows(&mut later.data, 32);
            }
            let mut s = ScrollStitcher::new(MAX_HEIGHT);
            s.push(first);
            let result = s.push_hinted(later, hint(f64::from(sign * 80)));
            assert_eq!(result, if sign > 0 { Push::Appended(80) } else { Push::Prepended(80) });
            assert_eq!(s.last_match().unwrap().mismatch, Some(0.0));
        }
    }

    #[test]
    fn hints_add_up_over_frames_that_did_not_move() {
        let p = periodic_page(600, 32, 64);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 0, 200, 0, 0));
        // The app hasn't drawn the first step yet.
        assert_eq!(s.push_hinted(view(&p, 0, 200, 0, 0), hint(40.0)), Push::Unchanged);
        assert_eq!(s.push_hinted(view(&p, 80, 200, 0, 0), hint(40.0)), Push::Appended(80));
        assert_eq!(s.last_match().unwrap().hint, Some((80, HintUse::Window)));
    }

    #[test]
    fn hinted_sessions_stitch_like_unhinted_ones() {
        let p = page(600, 32);
        let (h, hd, ft) = (150, 12, 8);
        let steps = [0usize, 30, 75, 75, 140, 200, 260, 330];
        let mut plain = ScrollStitcher::new(MAX_HEIGHT);
        let mut hinted = ScrollStitcher::new(MAX_HEIGHT);
        let mut prev = 0;
        for &y in &steps {
            plain.push(view(&p, y, h, hd, ft));
            // Hints a bit off (apps accelerate and animate).
            let d = (y as f64 - prev as f64) * 0.8;
            hinted.push_hinted(view(&p, y, h, hd, ft), if d == 0.0 { None } else { hint(d) });
            prev = y;
        }
        assert_eq!(plain.image(), hinted.image());
        assert_eq!(hinted.image(), expected(&p, 0, 330, h, hd, ft));
        assert!(hinted.calibration().trusted());
    }

    #[test]
    fn hints_pointing_the_wrong_way_still_stitch_and_get_flipped() {
        let p = page(800, 32);
        let mut s = ScrollStitcher::new(MAX_HEIGHT);
        s.push(view(&p, 0, 150, 0, 0));
        let mut y = 0;
        for _ in 0..6 {
            y += 40;
            let push = s.push_hinted(view(&p, y, 150, 0, 0), hint(-40.0));
            assert_eq!(push, Push::Appended(40));
        }
        assert_eq!(s.calibration().orientation, -1.0);
        assert_eq!(s.last_match().unwrap().hint, Some((40, HintUse::Window)));
        assert_eq!(s.summary().hint_rejected, 0);
        assert_eq!(s.image(), expected(&p, 0, y, 150, 0, 0));
    }
}
